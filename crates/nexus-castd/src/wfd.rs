//! Miracast (Wi-Fi Display) as the source: the RTSP talk M1 to M7 with a sink,
//! as plain text in and text out. The sockets and the picture are elsewhere.

use crate::{Result, text};

pub const PORT: u16 = 7236;
const HEAD: usize = 8 * 1024;
const BODY: usize = 8 * 1024;
const URL: &str = "rtsp://localhost/wfd1.0";

/// One RTSP request or answer.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Message {
    pub first: String,
    pub headers: Vec<(String, String)>,
    pub body: String,
}

impl Message {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
    }

    pub fn encode(&self) -> String {
        let mut out = format!("{}\r\n", self.first);
        for (key, value) in &self.headers {
            out.push_str(&format!("{key}: {value}\r\n"));
        }
        if !self.body.is_empty() {
            out.push_str(&format!(
                "Content-Type: text/parameters\r\nContent-Length: {}\r\n",
                self.body.len()
            ));
        }
        out.push_str("\r\n");
        out.push_str(&self.body);
        out
    }

    pub fn new(first: impl Into<String>, headers: &[(&str, &str)], body: &str) -> Self {
        Self {
            first: first.into(),
            headers: headers
                .iter()
                .map(|(k, v)| (k.to_string(), v.to_string()))
                .collect(),
            body: body.into(),
        }
    }
}

/// Take one whole message from the front of `data`.
pub fn take(data: &mut Vec<u8>) -> Result<Option<Message>> {
    let Some(end) = data.windows(4).position(|w| w == b"\r\n\r\n") else {
        return if data.len() > HEAD {
            Err("headers too long".into())
        } else {
            Ok(None)
        };
    };
    if end > HEAD {
        return Err("headers too long".into());
    }
    let head = std::str::from_utf8(&data[..end]).map_err(text)?;
    let mut lines = head.split("\r\n");
    let mut message = Message {
        first: lines.next().unwrap_or_default().to_string(),
        ..Message::default()
    };
    for line in lines {
        let (key, value) = line.split_once(':').ok_or("a header without a name")?;
        message
            .headers
            .push((key.trim().to_string(), value.trim().to_string()));
    }
    let length = match message.header("Content-Length") {
        Some(n) => n.parse::<usize>().map_err(text)?,
        None => 0,
    };
    if length > BODY {
        return Err("body too long".into());
    }
    let Some(body) = data.get(end + 4..end + 4 + length) else {
        return Ok(None);
    };
    message.body = String::from_utf8(body.to_vec()).map_err(text)?;
    data.drain(..end + 4 + length);
    Ok(Some(message))
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Video {
    /// The bit of the CEA table.
    pub bit: u32,
    pub width: u32,
    pub height: u32,
    pub rate: u32,
}

/// What we can send, best first. 640x480p60 every sink must take.
const MODES: [Video; 3] = [
    Video {
        bit: 7,
        width: 1920,
        height: 1080,
        rate: 30,
    },
    Video {
        bit: 5,
        width: 1280,
        height: 720,
        rate: 30,
    },
    Video {
        bit: 0,
        width: 640,
        height: 480,
        rate: 60,
    },
];

/// The best mode in the sink's `wfd_video_formats`, at most `most` high.
pub fn choose_video(formats: &str, most: u32) -> Option<Video> {
    // native preferred profile level CEA VESA HH ...
    let cea = u32::from_str_radix(formats.split_whitespace().nth(4)?, 16).ok()?;
    MODES
        .into_iter()
        .find(|m| m.height <= most.max(480) && cea & (1 << m.bit) != 0)
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Stream {
    pub video: Video,
    pub sound: bool,
    /// The sink's port for RTP.
    pub port: u16,
}

#[derive(Debug, PartialEq)]
pub enum Step {
    Send(Message),
    /// Start sending picture and sound.
    Play(Stream),
    /// The sink asked for an end, or answered with one.
    End,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum State {
    M1,
    M3,
    M4,
    M5,
    Setup,
    Play,
    Playing,
}

pub struct Source {
    state: State,
    sequence: u32,
    session: String,
    host: String,
    most: u32,
    stream: Option<Stream>,
}

impl Source {
    /// `host` is our address as the sink reaches it, `most` the tallest
    /// picture we can encode in time.
    pub fn new(host: &str, session: &str, most: u32) -> Self {
        Self {
            state: State::M1,
            sequence: 0,
            session: session.into(),
            host: host.into(),
            most,
            stream: None,
        }
    }

    fn request(&mut self, first: &str, extra: &[(&str, &str)], body: &str) -> Step {
        self.sequence += 1;
        let mut message = Message::new(first, &[], body);
        message
            .headers
            .push(("CSeq".into(), self.sequence.to_string()));
        for (k, v) in extra {
            message.headers.push((k.to_string(), v.to_string()));
        }
        Step::Send(message)
    }

    /// M1, sent as soon as the sink has connected.
    pub fn start(&mut self) -> Step {
        self.request("OPTIONS * RTSP/1.0", &[("Require", "org.wfa.wfd1.0")], "")
    }

    /// M16, to be sent every half minute while playing.
    pub fn keep_alive(&mut self) -> Step {
        let session = self.session.clone();
        self.request(
            &format!("GET_PARAMETER {URL} RTSP/1.0"),
            &[("Session", &session)],
            "",
        )
    }

    pub fn receive(&mut self, message: &Message) -> Result<Vec<Step>> {
        if message.first.starts_with("RTSP/") {
            self.answer(message)
        } else {
            self.asked(message)
        }
    }

    fn answer(&mut self, message: &Message) -> Result<Vec<Step>> {
        if message.first.split(' ').nth(1) != Some("200") {
            return Err(format!("the screen said no: {}", message.first));
        }
        match self.state {
            State::M1 => {
                self.state = State::M3;
                Ok(vec![self.request(
                    &format!("GET_PARAMETER {URL} RTSP/1.0"),
                    &[],
                    "wfd_video_formats\r\nwfd_audio_codecs\r\nwfd_client_rtp_ports\r\n",
                )])
            }
            State::M3 => {
                let value = |name: &str| {
                    message
                        .body
                        .lines()
                        .find_map(|l| l.strip_prefix(name)?.strip_prefix(':'))
                        .map(str::trim)
                };
                let video = value("wfd_video_formats")
                    .and_then(|f| choose_video(f, self.most))
                    .ok_or("the screen offers no picture we can send")?;
                let sound = value("wfd_audio_codecs").is_some_and(|c| {
                    c.split(',').any(|codec| {
                        let mut words = codec.split_whitespace();
                        words.next() == Some("AAC")
                            && words
                                .next()
                                .and_then(|m| u32::from_str_radix(m, 16).ok())
                                .is_some_and(|m| m & 1 != 0)
                    })
                });
                let port: u16 = value("wfd_client_rtp_ports")
                    .and_then(|p| p.split_whitespace().nth(1)?.parse().ok())
                    .filter(|p| *p >= 1024)
                    .ok_or("the screen gave no port")?;
                self.stream = Some(Stream { video, sound, port });
                self.state = State::M4;
                let audio = if sound {
                    "wfd_audio_codecs: AAC 00000001 00\r\n"
                } else {
                    ""
                };
                let body = format!(
                    "wfd_video_formats: 00 00 01 10 {:08X} 00000000 00000000 00 0000 0000 00 none none\r\n\
                     {audio}wfd_presentation_URL: rtsp://{}/wfd1.0/streamid=0 none\r\n\
                     wfd_client_rtp_ports: RTP/AVP/UDP;unicast {port} 0 mode=play\r\n",
                    1u32 << video.bit,
                    self.host
                );
                Ok(vec![self.request(
                    &format!("SET_PARAMETER {URL} RTSP/1.0"),
                    &[],
                    &body,
                )])
            }
            State::M4 => {
                self.state = State::M5;
                Ok(vec![self.request(
                    &format!("SET_PARAMETER {URL} RTSP/1.0"),
                    &[],
                    "wfd_trigger_method: SETUP\r\n",
                )])
            }
            State::M5 => {
                self.state = State::Setup;
                Ok(Vec::new())
            }
            // Answers to keep-alives, and to M2 of no consequence.
            _ => Ok(Vec::new()),
        }
    }

    fn asked(&mut self, message: &Message) -> Result<Vec<Step>> {
        let method = message.first.split(' ').next().unwrap_or_default();
        let number = message
            .header("CSeq")
            .filter(|n| n.len() <= 10 && n.bytes().all(|b| b.is_ascii_digit()))
            .ok_or("a request without a number")?
            .to_string();
        let session = self.session.clone();
        let reply = |headers: &[(&str, &str)]| {
            let mut all = vec![("CSeq", number.as_str())];
            all.extend_from_slice(headers);
            Step::Send(Message::new("RTSP/1.0 200 OK", &all, ""))
        };
        Ok(match (method, self.state) {
            ("OPTIONS", _) => vec![reply(&[(
                "Public",
                "org.wfa.wfd1.0, SETUP, TEARDOWN, PLAY, PAUSE, GET_PARAMETER, SET_PARAMETER",
            )])],
            ("SETUP", State::Setup) => {
                let asked = message.header("Transport").unwrap_or_default();
                let mut port = self.stream.ok_or("too early")?.port;
                if let Some(p) = asked
                    .split(';')
                    .find_map(|p| p.strip_prefix("client_port="))
                    .and_then(|p| p.split('-').next()?.parse::<u16>().ok())
                    .filter(|p| *p >= 1024)
                {
                    port = p;
                }
                if let Some(stream) = &mut self.stream {
                    stream.port = port;
                }
                self.state = State::Play;
                let transport = format!("RTP/AVP/UDP;unicast;client_port={port};server_port=16384");
                vec![reply(&[
                    ("Session", &format!("{session};timeout=60")),
                    ("Transport", &transport),
                ])]
            }
            ("PLAY", State::Play) => {
                self.state = State::Playing;
                let stream = self.stream.ok_or("too early")?;
                vec![reply(&[("Session", &session)]), Step::Play(stream)]
            }
            ("TEARDOWN", _) => vec![reply(&[("Session", &session)]), Step::End],
            // PAUSE and a sink's own parameters (asking for a key frame).
            ("PAUSE" | "SET_PARAMETER" | "GET_PARAMETER", _) => {
                vec![reply(&[("Session", &session)])]
            }
            _ => vec![Step::Send(Message::new(
                "RTSP/1.0 406 Not Acceptable",
                &[("CSeq", &number)],
                "",
            ))],
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ok(body: &str) -> Message {
        Message::new("RTSP/1.0 200 OK", &[("CSeq", "1")], body)
    }

    fn ask(method: &str, headers: &[(&str, &str)]) -> Message {
        let mut all = vec![("CSeq", "9")];
        all.extend_from_slice(headers);
        Message::new(format!("{method} rtsp://x/wfd1.0 RTSP/1.0"), &all, "")
    }

    fn sent(steps: &[Step]) -> &Message {
        match &steps[0] {
            Step::Send(m) => m,
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn the_talk_from_m1_to_playing() {
        let mut source = Source::new("192.168.49.1", "1234", 1080);
        assert!(matches!(source.start(), Step::Send(m) if m.first.starts_with("OPTIONS")));
        let m3 = source.receive(&ok("")).unwrap();
        assert!(sent(&m3).body.contains("wfd_video_formats"));
        // M2 may arrive at any time.
        let m2 = source.receive(&ask("OPTIONS", &[])).unwrap();
        assert!(sent(&m2).header("Public").unwrap().contains("SETUP"));
        let m4 = source
            .receive(&ok(
                "wfd_video_formats: 00 00 02 10 000000A1 00000000 00000000 00 0000 0000 00 none none\r\n\
                 wfd_audio_codecs: LPCM 00000002 00, AAC 00000001 00\r\n\
                 wfd_client_rtp_ports: RTP/AVP/UDP;unicast 19000 0 mode=play\r\n",
            ))
            .unwrap();
        assert!(sent(&m4).body.contains("00000080") && sent(&m4).body.contains("AAC"));
        let m5 = source.receive(&ok("")).unwrap();
        assert!(sent(&m5).body.contains("SETUP"));
        assert!(source.receive(&ok("")).unwrap().is_empty());
        let setup = ask(
            "SETUP",
            &[("Transport", "RTP/AVP/UDP;unicast;client_port=19000")],
        );
        let m6 = source.receive(&setup).unwrap();
        assert!(
            sent(&m6)
                .header("Transport")
                .unwrap()
                .contains("client_port=19000")
        );
        let m7 = source.receive(&ask("PLAY", &[])).unwrap();
        assert!(
            matches!(m7[1], Step::Play(s) if s.port == 19000 && s.sound && s.video.height == 1080)
        );
        assert_eq!(source.receive(&ask("TEARDOWN", &[])).unwrap()[1], Step::End);
    }

    #[test]
    fn a_slow_computer_and_a_small_screen() {
        assert_eq!(choose_video("0 0 0 0 000000A1", 720).unwrap().height, 720);
        assert_eq!(choose_video("0 0 0 0 00000001", 1080).unwrap().height, 480);
        assert_eq!(choose_video("0 0 0 0 zz", 1080), None);
        assert_eq!(choose_video("", 1080), None);
    }

    #[test]
    fn messages_from_the_network_are_bounded() {
        let mut data = b"GET_PARAMETER x RTSP/1.0\r\nContent-Length: 3\r\n\r\nab".to_vec();
        assert_eq!(take(&mut data), Ok(None));
        data.push(b'c');
        assert_eq!(take(&mut data).unwrap().unwrap().body, "abc");
        assert!(data.is_empty());
        let mut huge = b"X\r\nContent-Length: 999999999999\r\n\r\n".to_vec();
        assert!(take(&mut huge).is_err());
        assert!(take(&mut vec![b'a'; HEAD + 1]).is_err());
    }
}
