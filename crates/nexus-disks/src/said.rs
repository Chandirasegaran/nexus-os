//! What has been told, and what is to be told now.

use crate::health::Drive;
use crate::space::{self, Room, What};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// Kept in the person's state folder.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Said {
    /// The start of the computer the failing disks were told in.
    pub boot: String,
    pub failing: Vec<String>,
    /// By mount point: the worst level told and not yet over.
    pub full: BTreeMap<PathBuf, u8>,
}

/// What a button opens.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Open {
    /// Files, on the Disks page.
    Disks,
    /// Disk Usage Analyzer on this folder.
    Analyzer(PathBuf),
    /// Apps, where packages nothing needs (old kernels too) are cleaned up.
    CleanUp,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Notice {
    pub summary: String,
    pub body: String,
    pub button: &'static str,
    pub open: Open,
    pub urgent: bool,
    mark: Mark,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Mark {
    Disk(String),
    Full(PathBuf, u8),
}

impl Notice {
    /// Notices about the same thing replace each other.
    pub fn same_thing(&self, other: &Notice) -> bool {
        match (&self.mark, &other.mark) {
            (Mark::Full(a, _), Mark::Full(b, _)) => a == b,
            (a, b) => a == b,
        }
    }
}

impl Said {
    /// Forget what is over: another start of the computer, or room again.
    pub fn settle(&mut self, boot: &str, rooms: &[Room]) {
        if self.boot != boot {
            self.boot = boot.to_owned();
            self.failing.clear();
        }
        for r in rooms.iter().filter(|r| r.enough_again()) {
            self.full.remove(&r.at);
        }
    }

    /// Everything that should be told now. `held`: the person does not want
    /// to be disturbed, so what is not urgent waits for the next look.
    pub fn due(&self, drives: &[Drive], rooms: &[Room], home: &Path, held: bool) -> Vec<Notice> {
        let mut out: Vec<Notice> = drives
            .iter()
            .filter(|d| d.reading.is_some_and(|r| r.failing) && !self.failing.contains(&d.key))
            .map(|d| Notice {
                summary: "A disk is failing".into(),
                body: format!(
                    "{} says it may stop working. Copy your files to another disk now.",
                    d.name
                ),
                button: "Show disk",
                open: Open::Disks,
                urgent: true,
                mark: Mark::Disk(d.key.clone()),
            })
            .collect();
        if held {
            return out;
        }
        let own_home = rooms.iter().any(|r| r.what == What::Home);
        for r in rooms {
            let level = r.level();
            if level <= self.full.get(&r.at).copied().unwrap_or(0) {
                continue;
            }
            out.push(full(r, level, own_home, home));
        }
        out
    }

    /// A notice was shown.
    pub fn record(&mut self, notice: &Notice) {
        match &notice.mark {
            Mark::Disk(key) => self.failing.push(key.clone()),
            Mark::Full(at, level) => {
                self.full.insert(at.clone(), *level);
            }
        }
    }
}

fn full(r: &Room, level: u8, own_home: bool, home: &Path) -> Notice {
    let how = if level > 1 { "almost" } else { "nearly" };
    let left = space::size(r.free);
    let boot = r.what == What::Boot;
    let whose = match r.what {
        What::Home => " for your files",
        What::System if own_home => " for the system",
        _ => "",
    };
    let body = match (boot, level) {
        (true, _) => format!("{left} left to start the computer from. Updates may fail."),
        (false, 1) => format!("{left} left{whose}."),
        (false, _) => {
            format!("{left} left{whose}. Saving and updates may fail. Free some space now.")
        }
    };
    let subject = if boot { "boot disk" } else { "disk" };
    let (button, open) = match r.what {
        What::Boot => ("See what can go", Open::CleanUp),
        What::Home => ("See what takes space", Open::Analyzer(home.to_owned())),
        What::System if own_home => ("See what takes space", Open::Analyzer(r.at.clone())),
        // One disk for all: the person's own files are what they can free.
        What::System => ("See what takes space", Open::Analyzer(home.to_owned())),
    };
    Notice {
        summary: format!("Your {subject} is {how} full"),
        body,
        button,
        open,
        urgent: false,
        mark: Mark::Full(r.at.clone(), level),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::health::Reading;

    const GB: u64 = 1_000_000_000;

    fn drive(key: &str, failing: Option<bool>) -> Drive {
        Drive {
            key: key.into(),
            name: format!("{key} (500 GB)"),
            reading: failing.map(|failing| Reading {
                failing,
                temperature: Some(30),
            }),
        }
    }

    fn room(what: What, at: &str, free: u64) -> Room {
        Room {
            what,
            at: at.into(),
            free,
            all: 500 * GB,
        }
    }

    /// One look, as the program makes it.
    fn look(said: &mut Said, boot: &str, drives: &[Drive], rooms: &[Room]) -> Vec<Notice> {
        said.settle(boot, rooms);
        let due = said.due(drives, rooms, Path::new("/home/me"), false);
        for n in &due {
            said.record(n);
        }
        due
    }

    #[test]
    fn a_failing_disk_is_told_once_at_each_start() {
        let mut said = Said::default();
        let disks = [
            drive("Good", Some(false)),
            drive("Stick", None),
            drive("Bad", Some(true)),
        ];
        let told = look(&mut said, "one", &disks, &[]);
        assert_eq!(told.len(), 1);
        assert!(told[0].urgent);
        assert_eq!(
            told[0].body,
            "Bad (500 GB) says it may stop working. Copy your files to another disk now."
        );
        assert!(look(&mut said, "one", &disks, &[]).is_empty());
        // A second disk is told by itself.
        let more = [drive("Bad", Some(true)), drive("Worse", Some(true))];
        assert_eq!(look(&mut said, "one", &more, &[]).len(), 1);
        // After a restart, again, while it is true.
        assert_eq!(look(&mut said, "two", &disks, &[]).len(), 1);
        let fine = [drive("Good", Some(false)), drive("Stick", None)];
        assert!(look(&mut said, "three", &fine, &[]).is_empty());
    }

    #[test]
    fn a_full_disk_is_told_again_only_after_room_was_made() {
        let mut said = Said::default();
        let mut at = |free| look(&mut said, "one", &[], &[room(What::System, "/", free)]);
        assert!(at(6 * GB).is_empty());
        assert_eq!(at(3 * GB)[0].body, "3.0 GB left.");
        assert!(at(3 * GB).is_empty());
        // A little room, and full again: not told.
        assert!(at(8 * GB).is_empty());
        assert!(at(3 * GB).is_empty());
        // Almost nothing: once more, stronger.
        let worse = at(300_000_000);
        assert_eq!(worse[0].summary, "Your disk is almost full");
        assert!(at(100_000_000).is_empty());
        assert!(at(3 * GB).is_empty());
        assert!(at(300_000_000).is_empty());
        // Room was made, and it ran out anew.
        assert!(at(10 * GB).is_empty());
        assert_eq!(at(3 * GB).len(), 1);
        // Straight to nothing is one notice, not two.
        assert!(at(20 * GB).is_empty());
        assert_eq!(at(0).len(), 1);
        assert!(at(3 * GB).is_empty());
        // It stays said after a restart.
        let still = [room(What::System, "/", 3 * GB)];
        assert!(look(&mut said, "two", &[], &still).is_empty());
    }

    #[test]
    fn do_not_disturb_holds_back_space_but_not_a_failing_disk() {
        let said = Said::default();
        let disks = [drive("Bad", Some(true))];
        let rooms = [room(What::System, "/", GB)];
        let due = said.due(&disks, &rooms, Path::new("/home/me"), true);
        assert_eq!(due.len(), 1);
        assert_eq!(due[0].open, Open::Disks);
    }

    #[test]
    fn each_disk_says_what_it_is_and_opens_the_right_place() {
        let said = Said::default();
        let home = PathBuf::from("/home/me");
        let rooms = [
            room(What::System, "/", GB),
            room(What::Home, "/home", GB),
            room(What::Boot, "/boot", 100_000_000),
        ];
        let due = said.due(&[], &rooms, &home, false);
        assert_eq!(due[0].body, "1.0 GB left for the system.");
        assert_eq!(due[0].open, Open::Analyzer("/".into()));
        assert_eq!(due[1].body, "1.0 GB left for your files.");
        assert_eq!(due[1].open, Open::Analyzer(home.to_owned()));
        assert_eq!(due[2].summary, "Your boot disk is nearly full");
        assert_eq!(due[2].open, Open::CleanUp);
        assert!(!due[0].same_thing(&due[1]));
        let one = said.due(&[], &rooms[..1], &home, false);
        assert_eq!(one[0].open, Open::Analyzer(home.to_owned()));
        assert!(one[0].same_thing(&due[0]));
    }
}
