//! What the person chose on the Update page. Root keeps it, since root acts on
//! it; only these fields can be written, never a name, path or address.

use super::{check, state_dir};
use crate::{work::Work, write_atomic};
use serde::{Deserialize, Serialize};
use std::{fs, io, path::Path};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Channel {
    #[default]
    Stable,
    Test,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Choices {
    /// Updates install by themselves: Debian's security fixes, our kernel,
    /// Firefox and NexusOS fixes. Off, nothing does.
    pub auto_fixes: bool,
    pub ask_new_version: bool,
    /// Seconds since 1970. Until then nothing installs by itself.
    pub paused_until: u64,
    pub avoid_metered: bool,
    /// The hours the person uses the computer: nothing installs by itself then.
    pub active_from: u8,
    pub active_to: u8,
    pub channel: Channel,
}

impl Default for Choices {
    fn default() -> Self {
        Self {
            auto_fixes: false,
            ask_new_version: true,
            paused_until: 0,
            avoid_metered: true,
            active_from: 8,
            active_to: 23,
            channel: Channel::Stable,
        }
    }
}

impl Choices {
    /// Whether `hour` is one the person uses the computer in.
    pub fn active(&self, hour: u8) -> bool {
        let (from, to) = (self.active_from, self.active_to);
        if from == to {
            false
        } else if from < to {
            (from..to).contains(&hour)
        } else {
            hour >= from || hour < to
        }
    }

    fn valid(&self) -> bool {
        self.active_from < 24 && self.active_to < 24
    }
}

pub fn load() -> Choices {
    fs::read(state_dir().join("choices.json"))
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .filter(Choices::valid)
        .unwrap_or_default()
}

/// The source file with the folder of the channel.
pub fn with_channel(source: &str, channel: Channel) -> String {
    let suite = match channel {
        Channel::Stable => "apt-index/",
        Channel::Test => "apt-index-test/",
    };
    source
        .lines()
        .map(|l| {
            if l.starts_with("Suites:") {
                format!("Suites: {suite}\n")
            } else {
                format!("{l}\n")
            }
        })
        .collect()
}

impl Work {
    pub fn set_choices(&self, new: &Choices) -> io::Result<()> {
        if !new.valid() {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "not a time of day"));
        }
        self.prepare()?;
        write_atomic(
            &self.state.join("choices.json"),
            &serde_json::to_vec(new)?,
        )?;
        if let Ok(old) = fs::read_to_string(check::SOURCE) {
            let changed = with_channel(&old, new.channel);
            if changed != old {
                write_atomic(Path::new(check::SOURCE), changed.as_bytes())?;
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nothing_installs_by_itself_until_asked() {
        assert!(!Choices::default().auto_fixes);
        // A file from before keeps what it says; what it lacks is off.
        let kept: Choices = serde_json::from_str(r#"{"auto_fixes":true}"#).unwrap();
        assert!(kept.auto_fixes);
        let partly: Choices = serde_json::from_str(r#"{"active_from":9}"#).unwrap();
        assert!(!partly.auto_fixes);
    }

    #[test]
    fn hours_and_channel() {
        let mut c = Choices::default();
        assert!(c.active(8) && c.active(22) && !c.active(23) && !c.active(3));
        (c.active_from, c.active_to) = (20, 4);
        assert!(c.active(23) && c.active(1) && !c.active(12));
        let s = "Types: deb\nSuites: apt-index/\nSigned-By: /k\n";
        assert_eq!(
            with_channel(s, Channel::Test),
            "Types: deb\nSuites: apt-index-test/\nSigned-By: /k\n"
        );
        assert_eq!(with_channel(&with_channel(s, Channel::Test), Channel::Stable), s);
    }

    #[test]
    fn only_these_fields_are_taken() {
        assert!(serde_json::from_str::<Choices>(r#"{"auto_fixes":false}"#).is_ok());
        assert!(serde_json::from_str::<Choices>(r#"{"url":"http://x"}"#).is_err());
        assert!(serde_json::from_str::<Choices>(r#"{"channel":"../x"}"#).is_err());
    }
}
