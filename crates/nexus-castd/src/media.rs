//! The pictures and the sound, encoded by GStreamer: as a live stream in small
//! files (Chromecast, speakers) or as MPEG-TS over RTP (Miracast).

use crate::{Result, text};
use gstreamer as gst;
use gstreamer::prelude::*;
use std::{net::IpAddr, os::fd::RawFd, path::Path};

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
const ENCODERS: [(&str, u32); 4] = [
    (
        "vah264enc aud=true key-int-max=30 b-frames=0 bitrate=8000",
        1080,
    ),
    (
        "vah264lpenc aud=true key-int-max=30 b-frames=0 bitrate=8000",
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

/// Encode a few test pictures: being installed does not mean that it works.
fn tried(encoder: &str, height: u32) -> std::result::Result<(), String> {
    let (width, height) = size_for(height);
    let format = format_for(encoder);
    let pipeline = gst::parse::launch(&format!(
        "videotestsrc num-buffers=5 ! video/x-raw,format={format},width={width},\
         height={height},framerate=30/1 ! {encoder} ! h264parse ! fakesink"
    ))
    .map_err(text)?;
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
            )
        }
        Out::Rtp { to, port } => format!(
            "mpegtsmux name=out alignment=7 ! rtpmp2tpay ! udpsink host={to} port={port} sync=false"
        ),
    };
    let (video_pad, audio_pad) = match out {
        Out::Live(_) => ("out.video", "out.audio"),
        Out::Rtp { .. } => ("out.", "out."),
    };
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
        let size = format!("width={width},height={height},pixel-aspect-ratio=1/1");
        // A still screen sends its picture once: it is repeated at the rate the
        // stream needs, until the next one comes.
        let steady = match picture {
            Picture::PipeWire { .. } => format!(
                "videoconvert ! videoscale add-borders=true ! video/x-raw,format={format},{size} ! \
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
             {encoder} ! h264parse config-interval=-1 ! queue ! {video_pad}"
        ));
    }
    let shape = "audio/x-raw,rate=48000,channels=2";
    let end = format!("audioconvert ! {aac} ! aacparse ! queue ! {audio_pad}");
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
                    let running = Self { pipeline, bus };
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

impl Drop for Running {
    fn drop(&mut self) {
        self.bus.set_flushing(true);
        let _ = self.pipeline.set_state(gst::State::Null);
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
