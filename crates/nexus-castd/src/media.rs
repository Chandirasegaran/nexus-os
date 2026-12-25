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
    Test,
}

pub enum Out<'a> {
    Live(&'a Path),
    Rtp { to: IpAddr, port: u16 },
}

fn there(element: &str) -> bool {
    gst::ElementFactory::find(element).is_some()
}

/// The H.264 encoder to use and the tallest picture it keeps up with.
pub fn encoder() -> Result<(&'static str, u32)> {
    gst::init().map_err(text)?;
    if there("vah264enc") {
        Ok(("vah264enc key-int-max=30 b-frames=0 bitrate=8000", 1080))
    } else if there("x264enc") {
        Ok((
            "x264enc tune=zerolatency speed-preset=veryfast key-int-max=30 bframes=0 bitrate=5000",
            720,
        ))
    } else if there("openh264enc") {
        Ok((
            "openh264enc gop-size=30 bitrate=5000000 complexity=low",
            720,
        ))
    } else {
        Err("This computer has no H.264 encoder.".into())
    }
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
                 playlist-location=\"{folder}/live.m3u8\" target-duration=1 playlist-length=5 \
                 max-files=8 send-keyframe-requests=true"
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
                "videoconvert ! videoscale add-borders=true ! video/x-raw,format=I420,{size} ! \
                 imagefreeze is-live=true allow-replace=true ! video/x-raw,framerate={rate}/1"
            ),
            _ => format!(
                "videorate ! videoconvert ! videoscale add-borders=true ! \
                 video/x-raw,format=I420,framerate={rate}/1,{size}"
            ),
        };
        all.push_str(&format!(
            " {source} ! queue leaky=downstream max-size-buffers=3 ! {steady} ! {encoder} ! \
             h264parse config-interval=-1 ! queue ! {video_pad}"
        ));
    }
    let source = match sound {
        Sound::None => None,
        Sound::Monitor => Some("pulsesrc device=@DEFAULT_MONITOR@"),
        Sound::Test => Some("audiotestsrc is-live=true wave=sine"),
    };
    if let Some(source) = source {
        all.push_str(&format!(
            " {source} ! queue ! audioconvert ! audioresample ! audio/x-raw,rate=48000,channels=2 ! \
             {aac} ! aacparse ! queue ! {audio_pad}"
        ));
    }
    Ok(all)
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
        let (encoder, height) = encoder()?;
        let height = height.min(most);
        let size = match height {
            1080.. => (1920, 1080),
            720.. => (1280, 720),
            _ => (640, 480),
        };
        let aac = if there("voaacenc") {
            "voaacenc bitrate=160000"
        } else {
            "avenc_aac bitrate=160000"
        };
        let rate = if size.1 == 480 { 60 } else { 30 };
        let all = describe(picture, sound, size, rate, encoder, aac, out)?;
        let pipeline = gst::parse::launch(&all).map_err(text)?;
        let bus = pipeline.bus().ok_or("no bus")?;
        let running = Self { pipeline, bus };
        running
            .pipeline
            .set_state(gst::State::Playing)
            .map_err(|_| "The picture could not be started.")?;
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
}
