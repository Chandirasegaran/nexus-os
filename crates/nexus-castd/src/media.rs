//! The pictures and the sound, encoded by GStreamer: as a live stream in small
//! files (Chromecast, speakers) or as MPEG-TS over RTP (Miracast).

use crate::{Result, text};
use gstreamer as gst;
use gstreamer::prelude::*;
use std::{
    io::Write,
    net::IpAddr,
    os::fd::RawFd,
    path::Path,
    sync::{
        Arc, Mutex,
        atomic::{AtomicUsize, Ordering},
        mpsc::{SyncSender, TrySendError, sync_channel},
    },
    time::{Duration, Instant},
};

/// Where the picture comes from.
pub enum Picture {
    None,
    /// A screen or window the person chose, through the portal.
    PipeWire {
        fd: RawFd,
        node: u32,
    },
    /// For the tests: a plain red picture.
    Test,
}

#[derive(Clone, Copy, PartialEq)]
pub enum Sound {
    None,
    /// All that this computer plays.
    Monitor,
    /// Where there is no sound output to listen to.
    Silence,
    Test,
}

pub enum Out<'a> {
    /// Both ways a Chromecast may take it: one endless file for whoever is
    /// added to the `Feed`, and small pieces in this folder.
    Live(&'a Path),
    Rtp { to: IpAddr, port: u16 },
}

fn there(element: &str) -> bool {
    gst::ElementFactory::find(element).is_some()
}

const NO_PICTURE: &str = "The picture could not be started.";

/// The H.264 encoders, the best first, each with the tallest picture it keeps
/// up with. The `va` ones count in kbit/s as x264 does, openh264 in bit/s.
/// Newer Intel chips have only the low-power `vah264lpenc`, which on some
/// drivers has no bit rate to set and then keeps its own quality.
/// The first asks for few bits while the picture stands still, which not every
/// chip can; without that they always send the full rate.
const ENCODERS: [(&str, u32); 5] = [
    (
        "vah264enc aud=true key-int-max=30 b-frames=0 bitrate=6000 rate-control=vbr",
        1080,
    ),
    (
        "vah264enc aud=true key-int-max=30 b-frames=0 bitrate=6000",
        1080,
    ),
    (
        "vah264lpenc aud=true key-int-max=30 b-frames=0 bitrate=6000",
        1080,
    ),
    (
        "x264enc tune=zerolatency speed-preset=veryfast key-int-max=30 bframes=0 bitrate=5000",
        720,
    ),
    ("openh264enc gop-size=30 bitrate=5000000 complexity=low", 720),
];

/// The raw picture an encoder takes from ordinary memory, as its own element
/// says: the video chips want NV12, openh264 wants I420.
fn format_for(encoder: &str) -> &'static str {
    let name = encoder.split(' ').next().unwrap_or_default();
    let Some(factory) = gst::init().ok().and_then(|()| gst::ElementFactory::find(name)) else {
        return "I420";
    };
    let takes = |format: &str| {
        let wanted = gst::Caps::builder("video/x-raw")
            .field("format", format)
            .build();
        factory.static_pad_templates().iter().any(|t| {
            t.direction() == gst::PadDirection::Sink && t.caps().can_intersect(&wanted)
        })
    };
    if !takes("I420") && takes("NV12") {
        "NV12"
    } else {
        "I420"
    }
}

fn size_for(height: u32) -> (u32, u32) {
    match height {
        1080.. => (1920, 1080),
        720.. => (1280, 720),
        _ => (640, 480),
    }
}

/// Brings a screen to the size of the television. The processor needs 35 to 60 ms
/// for each picture of a 2880x1800 screen, so with anything moving it falls
/// behind; the video chip does it with a tenth of that work.
const CHIP: &str = "vapostproc add-borders=true";
/// Smaller first: only then the colours, of fewer dots.
const PROCESSOR: &str = "videoscale add-borders=true ! videoconvert";

/// The way for `encoder`: the chip's when it is the chip's encoder and works.
fn scaler_for(encoder: &str, size: (u32, u32)) -> &'static str {
    if !encoder.starts_with("vah264") || !there("vapostproc") {
        return PROCESSOR;
    }
    let (width, height) = size;
    let line = format!(
        "videotestsrc num-buffers=3 ! video/x-raw,format=BGRx,width=1600,height=1000,framerate=30/1 ! \
         {CHIP} ! video/x-raw,format=NV12,width={width},height={height},pixel-aspect-ratio=1/1 ! \
         {encoder} ! fakesink"
    );
    match plays(&line) {
        Ok(()) => CHIP,
        Err(why) => {
            eprintln!("nexus-castd: vapostproc does not work here: {why}");
            PROCESSOR
        }
    }
}

/// Encode a few test pictures: being installed does not mean that it works.
fn tried(encoder: &str, height: u32) -> std::result::Result<(), String> {
    let (width, height) = size_for(height);
    let format = format_for(encoder);
    plays(&format!(
        "videotestsrc num-buffers=5 ! video/x-raw,format={format},width={width},\
         height={height},framerate=30/1 ! {encoder} ! h264parse ! fakesink"
    ))
}

/// Whether a short pipeline comes to its end.
fn plays(line: &str) -> std::result::Result<(), String> {
    let pipeline = gst::parse::launch(line).map_err(text)?;
    let bus = pipeline.bus().ok_or("no bus")?;
    let started = pipeline.set_state(gst::State::Playing);
    let wanted = [gst::MessageType::Error, gst::MessageType::Eos];
    let end = bus.timed_pop_filtered(gst::ClockTime::from_seconds(5), &wanted);
    let _ = pipeline.set_state(gst::State::Null);
    match end.as_ref().map(|m| m.view()) {
        Some(gst::MessageView::Eos(_)) => Ok(()),
        Some(gst::MessageView::Error(e)) => Err(format!("{} {:?}", e.error(), e.debug())),
        _ => Err(format!("no picture came out ({started:?})")),
    }
}

/// The first of `list` that is installed and works, no taller than `most`.
fn first_working(
    list: &[(&'static str, u32)],
    most: u32,
) -> impl Iterator<Item = (&'static str, u32)> {
    list.iter().filter_map(move |&(encoder, height)| {
        let name = encoder.split(' ').next().unwrap_or_default();
        if !there(name) {
            return None;
        }
        let height = height.min(most);
        match tried(encoder, height) {
            Ok(()) => Some((encoder, height)),
            Err(why) => {
                eprintln!("nexus-castd: {name} does not work here: {why}");
                None
            }
        }
    })
}

/// The H.264 encoder to use and the tallest picture it keeps up with.
pub fn encoder() -> Result<(&'static str, u32)> {
    gst::init().map_err(|e| {
        eprintln!("nexus-castd: {e}");
        NO_PICTURE
    })?;
    if !ENCODERS
        .iter()
        .any(|(e, _)| there(e.split(' ').next().unwrap_or_default()))
    {
        return Err("This computer has no H.264 encoder.".into());
    }
    first_working(&ENCODERS, 1080)
        .next()
        .ok_or_else(|| NO_PICTURE.into())
}

/// Where the endless file comes out, a buffer at a time.
const FEED: &str = "fakesink name=feed async=false sync=false signal-handoffs=true";
/// Buffers that may wait for one device, some 7 s. Behind that it goes on at a
/// new keyframe.
const WAITING: usize = 512;
/// So many waiting, some 2 s, mean that the network is too slow for the picture.
const SLOW: usize = 150;

type Piece = Arc<[u8]>;

/// One connection that is being fed.
struct Eater {
    to: SyncSender<Piece>,
    waiting: Arc<AtomicUsize>,
    /// The time its first cluster had: for it the film begins there.
    zero: Option<u64>,
    /// It fell behind and goes on at the next keyframe.
    lost: bool,
}

#[derive(Default)]
struct Feeding {
    /// The file's head, for a picture only.
    head: Vec<u8>,
    /// Everything since the newest keyframe.
    fresh: Vec<Piece>,
    eaters: Vec<Eater>,
    begun: bool,
    ended: bool,
    rate: Option<Rate>,
}

/// The encoder's bit rate, made smaller while the network cannot keep up: a
/// moving picture needs far more than a still one.
struct Rate {
    encoder: gst::Element,
    full: u32,
    now: u32,
    since: Instant,
}

impl Rate {
    fn of(encoder: gst::Element) -> Option<Self> {
        encoder.find_property("bitrate")?;
        let full = encoder.property_value("bitrate").get::<u32>().ok()?;
        Some(Self {
            encoder,
            full,
            now: full,
            since: Instant::now(),
        })
    }

    /// What the rate should be with so much waiting, if it is to change.
    fn next(&self, waiting: usize, since: Duration) -> Option<u32> {
        let next = if waiting > SLOW && since > Duration::from_secs(3) {
            (self.now / 5 * 3).max(self.full / 8)
        } else if waiting < SLOW / 10 && since > Duration::from_secs(20) {
            (self.now / 4 * 5).min(self.full)
        } else {
            self.now
        };
        (next != self.now).then_some(next)
    }

    fn follow(&mut self, waiting: usize) {
        if let Some(next) = self.next(waiting, self.since.elapsed()) {
            self.encoder.set_property("bitrate", next);
            eprintln!("nexus-castd: bit rate {}% of the full", u64::from(next) * 100 / u64::from(self.full.max(1)));
            (self.now, self.since) = (next, Instant::now());
        }
    }
}

/// The endless file of a live stream, for any number of connections. Each
/// begins with the file's head and the newest keyframe, at time 0: a player
/// otherwise shows nothing for as long as the stream has been running.
#[derive(Clone, Default)]
pub struct Feed(Arc<Mutex<Feeding>>);

/// The time of the Matroska cluster that `piece` begins, and where it stands.
fn cluster(piece: &[u8]) -> Option<(u64, std::ops::Range<usize>)> {
    let size = piece.strip_prefix(&[0x1f, 0x43, 0xb6, 0x75])?.first()?;
    // The length of a length is in its leading zeros; then Timestamp, 0xe7.
    let at = 5 + size.leading_zeros() as usize;
    let length = match piece.get(at..at + 2)? {
        [0xe7, n @ 0x81..=0x88] => usize::from(n & 0x0f),
        _ => return None,
    };
    let place = at + 2..at + 2 + length;
    let time = piece.get(place.clone())?;
    Some((time.iter().fold(0, |t, b| t << 8 | u64::from(*b)), place))
}

/// The same piece, `zero` earlier.
fn earlier(piece: &Piece, zero: u64) -> Piece {
    let Some((time, place)) = cluster(piece).filter(|_| zero > 0) else {
        return piece.clone();
    };
    let mut new = piece.to_vec();
    let bytes = time.saturating_sub(zero).to_be_bytes();
    let from = bytes.len() - place.len();
    new[place].copy_from_slice(&bytes[from..]);
    new.into()
}

impl Feeding {
    fn add(&mut self, piece: Piece) {
        let start = cluster(&piece).map(|c| c.0);
        if start.is_some() {
            self.fresh.clear();
        }
        // Sound alone has no clusters and nothing to begin with.
        let film = !self.head.is_empty();
        if film && (start.is_some() || !self.fresh.is_empty()) {
            self.fresh.push(piece.clone());
        }
        self.begun |= !film || start.is_some();
        self.eaters.retain_mut(|e| {
            if e.lost && film && start.is_none() {
                return true;
            }
            let zero = e.zero.or(start).unwrap_or(0);
            match e.to.try_send(earlier(&piece, zero)) {
                Ok(()) => {
                    e.waiting.fetch_add(1, Ordering::Relaxed);
                    (e.lost, e.zero) = (false, e.zero.or(start));
                }
                Err(TrySendError::Full(_)) => e.lost = true,
                Err(TrySendError::Disconnected(_)) => return false,
            }
            true
        });
        let waiting = |e: &Eater| e.waiting.load(Ordering::Relaxed);
        let most = self.eaters.iter().map(waiting).max();
        if let (Some(most), Some(rate)) = (most, &mut self.rate) {
            rate.follow(most);
        }
    }
}

impl Feed {
    fn new(sink: &gst::Element, encoder: Option<gst::Element>) -> Self {
        let feed = Self::default();
        lock(&feed.0).rate = encoder.and_then(Rate::of);
        let to = feed.0.clone();
        sink.connect("handoff", false, move |values| {
            let buffer = values.get(1)?.get::<gst::Buffer>().ok()?;
            let data = buffer.map_readable().ok()?;
            let mut to = lock(&to);
            if data.starts_with(&[0x1a, 0x45, 0xdf, 0xa3]) || (!to.begun && !to.head.is_empty() && cluster(&data).is_none()) {
                to.head.extend_from_slice(&data);
            } else {
                to.add(data.as_slice().into());
            }
            None
        });
        feed
    }

    /// Whether there is something to send yet.
    pub fn ready(&self) -> bool {
        lock(&self.0).begun
    }

    /// Feed `stream` until one side ends it.
    pub fn give(&self, stream: &mut impl Write) -> Result<()> {
        let (to, from) = sync_channel(WAITING);
        let waiting = Arc::new(AtomicUsize::new(0));
        let begin = {
            let mut all = lock(&self.0);
            if all.ended {
                return Ok(());
            }
            let zero = all.fresh.first().and_then(|p| cluster(p)).map(|c| c.0);
            let mut begin = all.head.clone();
            for piece in &all.fresh {
                begin.extend_from_slice(&earlier(piece, zero.unwrap_or(0)));
            }
            all.eaters.push(Eater {
                to,
                waiting: waiting.clone(),
                zero,
                lost: false,
            });
            begin
        };
        stream.write_all(&begin).map_err(text)?;
        while let Ok(piece) = from.recv() {
            // Counted after it was sent, so it may be ahead by one.
            let _ = waiting.try_update(Ordering::Relaxed, Ordering::Relaxed, |n| n.checked_sub(1));
            stream.write_all(&piece).map_err(text)?;
        }
        Ok(())
    }
}

fn lock<T>(shared: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    shared
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// The list a player reads first: what the pieces hold, so that it need not
/// guess. `h264` are the three bytes of the profile and level.
pub fn head(size: (i32, i32), h264: [u8; 3]) -> String {
    let [a, b, c] = h264;
    format!(
        "#EXTM3U\n#EXT-X-VERSION:3\n#EXT-X-STREAM-INF:BANDWIDTH=10000000,\
         CODECS=\"avc1.{a:02x}{b:02x}{c:02x},mp4a.40.2\",RESOLUTION={}x{},FRAME-RATE=30.000\n\
         live.m3u8\n",
        size.0, size.1
    )
}

/// The pipeline as `gst-launch` would write it.
pub fn describe(
    picture: &Picture,
    sound: Sound,
    size: (u32, u32),
    rate: u32,
    encoder: &str,
    aac: &str,
    out: &Out,
) -> Result<String> {
    let mut all = match out {
        Out::Live(folder) => {
            let folder = folder.to_str().filter(|f| !f.contains(['"', '\\']));
            let folder = folder.ok_or("an odd folder name")?;
            format!(
                "hlssink2 name=out location=\"{folder}/seg%05d.ts\" \
                 playlist-location=\"{folder}/live.m3u8\" target-duration=2 playlist-length=6 \
                 max-files=10 send-keyframe-requests=true"
            ) + &match picture {
                Picture::None => String::new(),
                _ => format!(" matroskamux name=mux streamable=true ! {FEED}"),
            }
        }
        Out::Rtp { to, port } => format!(
            "mpegtsmux name=out alignment=7 ! rtpmp2tpay ! udpsink host={to} port={port} sync=false"
        ),
    };
    let (video_pad, audio_pad) = match out {
        Out::Live(_) => ("out.video", "out.audio"),
        Out::Rtp { .. } => ("out.", "out."),
    };
    let live = matches!(out, Out::Live(_));
    let (width, height) = size;
    let format = format_for(encoder);
    let source = match picture {
        Picture::None => None,
        Picture::PipeWire { fd, node } => Some(format!(
            "pipewiresrc fd={fd} path={node} do-timestamp=true keepalive-time=1000"
        )),
        Picture::Test => Some("videotestsrc is-live=true pattern=red".into()),
    };
    if let Some(source) = source {
        let scaler = match picture {
            Picture::PipeWire { .. } => scaler_for(encoder, size),
            _ => PROCESSOR,
        };
        let size = format!("width={width},height={height},pixel-aspect-ratio=1/1");
        // A still screen sends its picture once: it is repeated at the rate the
        // stream needs, until the next one comes.
        let steady = match picture {
            Picture::PipeWire { .. } => format!(
                "{scaler} ! video/x-raw,format={format},{size} ! \
                 imagefreeze is-live=true allow-replace=true ! video/x-raw,framerate={rate}/1"
            ),
            _ => format!(
                "videorate ! videoconvert ! videoscale add-borders=true ! \
                 video/x-raw,format={format},framerate={rate}/1,{size}"
            ),
        };
        all.push_str(&format!(
            " {source} ! queue leaky=downstream max-size-buffers=3 ! {steady} ! \
             queue leaky=downstream max-size-buffers=3 max-size-bytes=0 max-size-time=0 ! \
             {encoder} name=enc ! {} h264parse config-interval=-1 ! queue ! {video_pad}",
            if live { "tee name=seen ! queue !" } else { "" }
        ));
        if live {
            all.push_str(" seen. ! queue ! h264parse name=pic ! mux.");
        }
    }
    let shape = "audio/x-raw,rate=48000,channels=2";
    let end = if live {
        let file = match picture {
            Picture::None => format!("audio/mpeg,stream-format=adts ! {FEED}"),
            _ => "mux.".into(),
        };
        format!(
            "audioconvert ! {aac} ! audio/mpeg,stream-format=raw ! tee name=heard ! queue ! \
             aacparse ! queue ! {audio_pad} heard. ! queue ! aacparse ! {file}"
        )
    } else {
        format!("audioconvert ! {aac} ! aacparse ! queue ! {audio_pad}")
    };
    match sound {
        Sound::None => {}
        // What the computer plays, over a silence of our own: a television
        // waits for sound that does not come, and so does the muxer. The sound
        // card must not set the pace either, it stands still when nothing plays.
        Sound::Monitor | Sound::Silence => {
            all.push_str(&format!(
                " audiomixer name=mix latency=200000000 ! {shape} ! {end} \
                 audiotestsrc is-live=true wave=silence ! {shape} ! mix."
            ));
            if sound == Sound::Monitor {
                all.push_str(&format!(
                    " pulsesrc device=@DEFAULT_MONITOR@ provide-clock=false ! queue ! \
                     audioconvert ! audioresample ! {shape} ! mix."
                ));
            }
        }
        Sound::Test => all.push_str(&format!(
            " audiotestsrc is-live=true wave=sine ! queue ! {shape} ! {end}"
        )),
    }
    Ok(all)
}

/// Whether what this computer plays can be listened to. One that only says
/// nothing for now is fine; one that cannot be opened is not.
fn monitor_opens() -> bool {
    let line = "pulsesrc device=@DEFAULT_MONITOR@ num-buffers=2 provide-clock=false ! fakesink";
    let Ok(pipeline) = gst::parse::launch(line) else {
        return false;
    };
    let _ = pipeline.set_state(gst::State::Playing);
    let error = pipeline.bus().and_then(|bus| {
        bus.timed_pop_filtered(
            gst::ClockTime::from_seconds(3),
            &[gst::MessageType::Error, gst::MessageType::Eos],
        )
    });
    let _ = pipeline.set_state(gst::State::Null);
    match error.as_ref().map(|m| m.view()) {
        Some(gst::MessageView::Error(e)) => {
            eprintln!("nexus-castd: no sound to listen to: {}", e.error());
            false
        }
        _ => true,
    }
}

/// A running pipeline; dropping it ends it.
pub struct Running {
    feed: Option<Feed>,
    pipeline: gst::Element,
    bus: gst::Bus,
}

impl Running {
    /// `failed` is called once if it stops by itself.
    pub fn start(
        picture: &Picture,
        sound: Sound,
        most: u32,
        out: &Out,
        failed: impl FnOnce(String) + Send + 'static,
    ) -> Result<Self> {
        gst::init().map_err(|e| {
            eprintln!("nexus-castd: {e}");
            NO_PICTURE
        })?;
        let aac = if there("voaacenc") {
            "voaacenc bitrate=160000"
        } else {
            "avenc_aac bitrate=160000"
        };
        let sound = match sound {
            Sound::Monitor if !monitor_opens() => {
                if matches!(picture, Picture::None) {
                    return Err("NexusOS finds no sound output to send.".into());
                }
                Sound::Silence
            }
            other => other,
        };
        let begin = |encoder: &str, height: u32| -> Option<Self> {
            let size = size_for(height);
            let rate = if size.1 == 480 { 60 } else { 30 };
            let launched = describe(picture, sound, size, rate, encoder, aac, out)
                .and_then(|all| gst::parse::launch(&all).map_err(text))
                .and_then(|pipeline| {
                    let bus = pipeline.bus().ok_or("no bus")?;
                    // Heard from the first buffer on, which is the file's head.
                    let part = |name| pipeline.downcast_ref::<gst::Bin>()?.by_name(name);
                    let running = Self {
                        feed: part("feed").map(|sink| Feed::new(&sink, part("enc"))),
                        pipeline,
                        bus,
                    };
                    let started = running.pipeline.set_state(gst::State::Playing);
                    started.map_err(|e| {
                        // The bus says why.
                        let why = running.bus.pop_filtered(&[gst::MessageType::Error]);
                        format!("{e}: {why:?}")
                    })?;
                    Ok(running)
                });
            if launched.is_ok() && !encoder.is_empty() {
                let name = encoder.split(' ').next().unwrap_or_default();
                eprintln!("nexus-castd: encoder {name}, {}x{}", size.0, size.1);
            }
            launched
                .map_err(|why| eprintln!("nexus-castd: {encoder}: {why}"))
                .ok()
        };
        let running = match picture {
            // Sound alone needs no video encoder.
            Picture::None => begin("", most),
            _ => first_working(&ENCODERS, most).find_map(|(e, h)| begin(e, h)),
        };
        let running = running.ok_or(match picture {
            Picture::None => "The sound could not be started.",
            _ => NO_PICTURE,
        })?;
        let bus = running.bus.clone();
        std::thread::Builder::new()
            .name("cast-gst".into())
            .spawn(move || {
                let wanted = [gst::MessageType::Error, gst::MessageType::Eos];
                // Sleeps until something happens; `None` once flushed.
                if let Some(message) = bus.timed_pop_filtered(gst::ClockTime::NONE, &wanted) {
                    failed(match message.view() {
                        gst::MessageView::Error(e) => e.error().to_string(),
                        _ => "the picture ended".into(),
                    });
                }
            })
            .map_err(text)?;
        Ok(running)
    }
}

impl Running {
    fn part(&self, name: &str) -> Option<gst::Element> {
        self.pipeline.downcast_ref::<gst::Bin>()?.by_name(name)
    }

    /// The endless file of `Out::Live`.
    pub fn feed(&self) -> Option<Feed> {
        self.feed.clone()
    }

    /// `head` of this stream, once the encoder has begun; `None` without a
    /// picture too.
    pub fn head(&self) -> Option<String> {
        let caps = self.part("pic")?.static_pad("src")?.current_caps()?;
        let caps = caps.structure(0)?;
        let data = caps.get::<gst::Buffer>("codec_data").ok()?;
        let data = data.map_readable().ok()?;
        let h264 = data.get(1..4)?.try_into().ok()?;
        Some(head(
            (caps.get("width").ok()?, caps.get("height").ok()?),
            h264,
        ))
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        self.bus.set_flushing(true);
        let _ = self.pipeline.set_state(gst::State::Null);
        if let Some(feed) = &self.feed {
            let mut all = lock(&feed.0);
            all.ended = true;
            all.eaters.clear();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_pipelines_name_their_parts() {
        let live = describe(
            &Picture::PipeWire { fd: 7, node: 42 },
            Sound::Monitor,
            (1280, 720),
            30,
            "enc",
            "aac",
            &Out::Live(Path::new("/run/x")),
        )
        .unwrap();
        assert!(live.contains("fd=7 path=42") && live.contains("out.video"));
        assert!(live.contains("imagefreeze"));
        assert!(live.contains("@DEFAULT_MONITOR@") && live.contains("out.audio"));
        assert_eq!(live.matches("name=feed").count(), 1);
        assert!(head((1280, 720), [0x64, 0, 0x1f]).contains("\"avc1.64001f,mp4a.40.2\""));
        let rtp = describe(
            &Picture::Test,
            Sound::None,
            (640, 480),
            60,
            "enc",
            "aac",
            &Out::Rtp {
                to: "192.168.1.2".parse().unwrap(),
                port: 19000,
            },
        )
        .unwrap();
        assert!(rtp.contains("host=192.168.1.2 port=19000") && !rtp.contains("audio"));
        assert!(
            describe(
                &Picture::None,
                Sound::Test,
                (1, 1),
                1,
                "",
                "",
                &Out::Live(Path::new("/a\"b"))
            )
            .is_err()
        );
    }

    #[test]
    fn whoever_comes_late_begins_at_zero_with_a_keyframe() {
        let piece = |time: u16, tail: u8| -> Piece {
            let [a, b] = time.to_be_bytes();
            let mut all = vec![0x1f, 0x43, 0xb6, 0x75, 1, 255, 255, 255, 255, 255, 255, 255];
            all.extend([0xe7, 0x82, a, b, tail]);
            all.into()
        };
        let feed = Feed::default();
        lock(&feed.0).head = b"head".to_vec();
        let add = |p: Piece| lock(&feed.0).add(p);
        add(b"no keyframe yet".as_slice().into());
        assert!(!feed.ready());
        add(piece(1000, 1));
        add(b"old".as_slice().into());
        add(piece(7000, 2));
        add(b"new".as_slice().into());
        assert!(feed.ready());
        // Two more come once the device listens; the end of the feed ends it.
        let later = feed.clone();
        let more = std::thread::spawn(move || {
            while lock(&later.0).eaters.is_empty() {
                std::thread::yield_now();
            }
            lock(&later.0).add(piece(9000, 3));
            lock(&later.0).eaters.clear();
        });
        let mut out = Vec::new();
        feed.give(&mut out).unwrap();
        more.join().unwrap();
        let want = [b"head", &piece(0, 2)[..], b"new", &piece(2000, 3)[..]].concat();
        assert_eq!(out, want);
        assert_eq!(cluster(b"head"), None);
        assert_eq!(cluster(&[0x1f, 0x43, 0xb6, 0x75, 0]), None);
    }

    #[test]
    fn a_slow_network_gets_a_lighter_picture() {
        gst::init().unwrap();
        let encoder = gst::ElementFactory::make("x264enc")
            .property("bitrate", 5000u32)
            .build()
            .unwrap();
        let mut rate = Rate::of(encoder.clone()).unwrap();
        let long = Duration::from_secs(60);
        assert_eq!(rate.next(0, long), None);
        assert_eq!(rate.next(SLOW + 1, Duration::from_secs(1)), None);
        assert_eq!(rate.next(SLOW + 1, long), Some(3000));
        rate.since -= long;
        rate.follow(SLOW + 1);
        assert_eq!(encoder.property::<u32>("bitrate"), 3000);
        rate.now = 700;
        assert_eq!(rate.next(SLOW + 1, long), Some(625));
        assert_eq!(rate.next(0, long), Some(875));
        rate.now = 4900;
        assert_eq!(rate.next(0, long), Some(5000));
    }

    /// Containers have no video chip: an encoder that takes what `vah264enc`
    /// takes, NV12 and nothing else.
    mod stand_in {
        use gst::{glib, prelude::*, subclass::prelude::*};
        use gstreamer as gst;
        use std::sync::OnceLock;

        #[derive(Default)]
        pub struct Nv12Only;

        #[glib::object_subclass]
        impl ObjectSubclass for Nv12Only {
            const NAME: &'static str = "NexusTestNv12Only";
            type Type = StandIn;
            type ParentType = gst::Bin;
        }

        impl ObjectImpl for Nv12Only {
            fn constructed(&self) {
                self.parent_constructed();
                let bin = self.obj();
                let inside = gst::ElementFactory::make("x264enc").build().unwrap();
                bin.add(&inside).unwrap();
                for (template, name) in Self::pad_templates().iter().zip(["sink", "src"]) {
                    let target = inside.static_pad(name).unwrap();
                    let pad = gst::GhostPad::builder_from_template(template)
                        .name(name)
                        .build();
                    pad.set_target(Some(&target)).unwrap();
                    bin.add_pad(&pad).unwrap();
                }
            }
        }
        impl GstObjectImpl for Nv12Only {}
        impl ElementImpl for Nv12Only {
            fn metadata() -> Option<&'static gst::subclass::ElementMetadata> {
                static DATA: OnceLock<gst::subclass::ElementMetadata> = OnceLock::new();
                Some(DATA.get_or_init(|| {
                    gst::subclass::ElementMetadata::new("NV12 only", "Codec", "test", "test")
                }))
            }
            fn pad_templates() -> &'static [gst::PadTemplate] {
                static PADS: OnceLock<Vec<gst::PadTemplate>> = OnceLock::new();
                PADS.get_or_init(|| {
                    let pad = |name, way, caps: gst::Caps| {
                        gst::PadTemplate::new(name, way, gst::PadPresence::Always, &caps).unwrap()
                    };
                    let nv12 = gst::Caps::builder("video/x-raw")
                        .field("format", "NV12")
                        .build();
                    let h264 = gst::Caps::builder("video/x-h264").build();
                    vec![
                        pad("sink", gst::PadDirection::Sink, nv12),
                        pad("src", gst::PadDirection::Src, h264),
                    ]
                })
            }
        }
        impl BinImpl for Nv12Only {}

        glib::wrapper! {
            pub struct StandIn(ObjectSubclass<Nv12Only>)
                @extends gst::Bin, gst::Element, gst::Object;
        }

        pub fn register() {
            static ONCE: OnceLock<()> = OnceLock::new();
            ONCE.get_or_init(|| {
                gst::init().unwrap();
                let rank = gst::Rank::NONE;
                gst::Element::register(None, "nexustestnv12", rank, StandIn::static_type())
                    .unwrap();
            });
        }
    }

    #[test]
    fn an_encoder_that_takes_only_nv12_can_be_linked() {
        stand_in::register();
        for picture in [Picture::PipeWire { fd: 0, node: 1 }, Picture::Test] {
            let all = describe(
                &picture,
                Sound::None,
                (640, 480),
                30,
                "nexustestnv12",
                "",
                &Out::Rtp {
                    to: "127.0.0.1".parse().unwrap(),
                    port: 19000,
                },
            )
            .unwrap();
            gst::parse::launch(&all).unwrap();
        }
    }

    #[test]
    fn an_encoder_that_does_not_work_is_passed_over() {
        stand_in::register();
        let list = [
            ("nosuchencoder", 1080),
            ("identity error-after=1 ! x264enc", 1080),
            ("capsfilter caps=video/x-raw,format=Y444 ! x264enc", 1080),
            ("nexustestnv12", 720),
        ];
        let first = first_working(&list, 1080).next();
        assert_eq!(first, Some(("nexustestnv12", 720)));
    }
}
