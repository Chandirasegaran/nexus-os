//! Sound from the other side, played through PipeWire's own `pw-cat`, which
//! runs only while something plays.

use ironrdp::rdpsnd::{
    client::RdpsndClientHandler,
    pdu::{AudioFormat, AudioFormatFlags, PitchPdu, VolumePdu, WaveFormat},
};
use std::{
    borrow::Cow,
    io::Write as _,
    process::{Command, Stdio},
    sync::mpsc::{SyncSender, sync_channel},
};

/// Blocks waiting to be played; more are dropped rather than heard late.
const QUEUE: usize = 32;

#[derive(Debug)]
pub struct Player {
    formats: Vec<AudioFormat>,
    /// The playing thread and the rate it was started for.
    out: Option<(u32, u16, SyncSender<Vec<u8>>)>,
}

fn pcm(rate: u32, channels: u16) -> AudioFormat {
    AudioFormat {
        format: WaveFormat::PCM,
        n_channels: channels,
        n_samples_per_sec: rate,
        n_avg_bytes_per_sec: rate * u32::from(channels) * 2,
        n_block_align: channels * 2,
        bits_per_sample: 16,
        data: None,
    }
}

impl Default for Player {
    fn default() -> Self {
        Self {
            formats: vec![pcm(48_000, 2), pcm(44_100, 2)],
            out: None,
        }
    }
}

fn start(rate: u32, channels: u16) -> SyncSender<Vec<u8>> {
    let (tx, rx) = sync_channel::<Vec<u8>>(QUEUE);
    std::thread::spawn(move || {
        let child = Command::new("pw-cat")
            .args(["--playback", "--raw", "--format", "s16"])
            .arg(format!("--rate={rate}"))
            .arg(format!("--channels={channels}"))
            .args(["--media-role", "Communication", "-"])
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn();
        // Without PipeWire there is silence.
        let Ok(mut child) = child else { return };
        if let Some(mut pipe) = child.stdin.take() {
            while let Ok(block) = rx.recv() {
                if pipe.write_all(&block).is_err() {
                    break;
                }
            }
        }
        // End of input: what is queued plays out, then it leaves.
        let _ = child.wait();
    });
    tx
}

impl RdpsndClientHandler for Player {
    fn get_flags(&self) -> AudioFormatFlags {
        AudioFormatFlags::ALIVE
    }
    fn get_formats(&self) -> &[AudioFormat] {
        &self.formats
    }
    fn choose_formats(&self, offered: &[AudioFormat]) -> Vec<AudioFormat> {
        offered
            .iter()
            .filter(|o| {
                o.format == WaveFormat::PCM
                    && o.bits_per_sample == 16
                    && matches!(o.n_channels, 1 | 2)
                    && (8_000..=192_000).contains(&o.n_samples_per_sec)
            })
            .cloned()
            .collect()
    }
    fn wave(&mut self, format: &AudioFormat, _: u32, data: Cow<'_, [u8]>) {
        let want = (format.n_samples_per_sec, format.n_channels);
        if self.out.as_ref().is_none_or(|o| (o.0, o.1) != want) {
            self.out = Some((want.0, want.1, start(want.0, want.1)));
        }
        if let Some((_, _, tx)) = &self.out {
            let _ = tx.try_send(data.into_owned());
        }
    }
    fn set_volume(&mut self, _: VolumePdu) {}
    fn set_pitch(&mut self, _: PitchPdu) {}
    fn close(&mut self) {
        self.out = None;
    }
}
