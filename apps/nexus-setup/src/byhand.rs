//! Partitions by hand: a copy of the disk that the user changes. The engine's
//! own planner carries the wishes out on it, so the page shows exactly what an
//! installation would do; the real disk is not touched.

use crate::Lang;
use nexus_installer::answers::{Change, Fs, Use};
use nexus_installer::plan::hand::{self, Auto, Item, Preview, What, part_ref};
use nexus_installer::probe::{Disk, Part, Probe};

pub const USES: [Use; 5] = [Use::Root, Use::Home, Use::Boot, Use::Swap, Use::Data];
pub const FILE_SYSTEMS: [Fs; 3] = [Fs::Ext4, Fs::Btrfs, Fs::Xfs];
const GIB: u64 = 1 << 30;

#[derive(Debug, Default)]
pub struct Hand {
    pub changes: Vec<Change>,
    undo: Vec<Vec<Change>>,
    /// The first sector of the chosen piece of the disk.
    pub sel: u64,
    /// What the editor holds until "Apply".
    pub mount: Option<Use>,
    pub fs: Fs,
    pub format: bool,
    pub size: String,
    pub typed: String,
    /// The name is being asked, to delete.
    pub asking: bool,
    /// Why the last wish was not taken.
    pub note: Option<(&'static str, String)>,
}

/// What the machine and the other pages say.
#[derive(Clone, Copy)]
pub struct Ground<'a> {
    pub probe: &'a Probe,
    pub disk: &'a Disk,
    pub encrypt: bool,
    pub username: &'a str,
}

impl Ground<'_> {
    fn preview(&self, changes: &[Change]) -> Preview {
        hand::preview(self.probe, self.disk, changes, self.encrypt, self.username)
    }

    pub fn gib(&self, sectors: u64) -> u64 {
        sectors * self.disk.sector / GIB
    }

    fn mib(&self, sectors: u64) -> u64 {
        (sectors * self.disk.sector) >> 20
    }

    pub fn part(&self, item: &Item) -> Option<&Part> {
        (!item.free && !item.new)
            .then(|| self.disk.partitions.iter().find(|p| p.path == item.path))
            .flatten()
    }
}

/// Pieces worth showing: slivers of free space are only alignment.
pub fn shown<'a>(found: &'a Preview, disk: &Disk) -> Vec<&'a Item> {
    found
        .items
        .iter()
        .filter(|i| !i.free || i.sectors * disk.sector >= 16 << 20)
        .collect()
}

/// Formatting is not a choice for these.
pub fn must_format(mount: Option<Use>, p: &Part) -> bool {
    match mount {
        Some(Use::Root | Use::Boot | Use::Swap) => true,
        Some(Use::Home | Use::Data) => {
            p.windows || p.linux.is_some() || !matches!(p.fstype.as_str(), "ext4" | "btrfs" | "xfs")
        }
        None => false,
    }
}

/// True when formatting or deleting `p` loses something.
pub fn holds_something(p: &Part) -> bool {
    !p.fstype.is_empty() || p.bitlocker
}

impl Hand {
    pub fn preview(&self, g: Ground) -> Preview {
        g.preview(&self.changes)
    }

    /// The chosen piece, or the largest free one.
    pub fn chosen<'a>(&self, found: &'a Preview) -> Option<&'a Item> {
        found
            .items
            .iter()
            .find(|i| i.start == self.sel)
            .or_else(|| {
                found
                    .items
                    .iter()
                    .filter(|i| i.free)
                    .max_by_key(|i| i.sectors)
            })
            .or_else(|| found.items.first())
    }

    /// Fills the editor from the chosen piece.
    pub fn select(&mut self, g: Ground, start: u64) {
        self.sel = start;
        self.asking = false;
        self.typed.clear();
        self.note = None;
        let found = self.preview(g);
        let Some(item) = self.chosen(&found) else {
            return;
        };
        self.sel = item.start;
        if item.free {
            let taken = |u| found.items.iter().any(|i| i.mount == Some(u));
            self.mount = [Use::Root, Use::Home, Use::Data, Use::Swap]
                .into_iter()
                .find(|u| !taken(*u));
            self.fs = Fs::Ext4;
            self.format = true;
            let all = g.gib(item.sectors);
            self.size = match self.mount {
                Some(Use::Root) => all.min(60),
                Some(Use::Swap) => all.min(8),
                _ => all,
            }
            .to_string();
        } else {
            self.mount = item.mount;
            self.format = item.format.is_some();
            self.fs = item.format.unwrap_or_default();
            self.size = g.gib(item.sectors).to_string();
        }
    }

    /// Takes `changes` if the planner can carry out every one of them.
    fn commit(&mut self, g: Ground, changes: Vec<Change>) -> bool {
        if let Some((_, r)) = g.preview(&changes).invalid.into_iter().next() {
            self.note = Some((r.code, r.message));
            return false;
        }
        self.undo
            .push(std::mem::replace(&mut self.changes, changes));
        true
    }

    fn refuse(&mut self, code: &'static str, message: &str) {
        self.note = Some((code, message.to_string()));
    }

    /// Where the change for an existing partition is, if there is one.
    fn of(&self, path: &str) -> Option<usize> {
        self.changes
            .iter()
            .position(|c| c.part().is_some_and(|p| p.path == path))
    }

    /// "Apply" for an existing or a new partition.
    pub fn apply(&mut self, g: Ground) {
        self.note = None;
        let found = self.preview(g);
        let Some(item) = self.chosen(&found).cloned() else {
            return;
        };
        let mut changes = self.changes.clone();
        if let Some(n) = item.change {
            let Some(mount) = self.mount else {
                return self.refuse("no-use", "Choose what the partition is for.");
            };
            let fs = if mount == Use::Boot {
                Fs::Ext4
            } else {
                self.fs
            };
            if let Change::Create { start, mib, .. } = changes[n] {
                changes[n] = Change::Create {
                    start,
                    mib,
                    mount,
                    fs,
                };
            }
        } else if let Some(p) = g.part(&item) {
            let at = self.of(&p.path);
            let now = g.gib(item.sectors);
            let size = self.size.trim().parse::<u64>().ok();
            // An unchanged number keeps a size that was set before.
            let kept = match at.map(|i| &self.changes[i]) {
                Some(Change::Set { shrink_mib, .. }) => *shrink_mib,
                _ => None,
            };
            let shrink = match size {
                Some(s) if s != now && s < g.gib(p.sectors) => Some(s * 1024),
                Some(s) if s == now => kept,
                Some(s) if s == g.gib(p.sectors) => None,
                _ => return self.refuse("size", "Type a smaller size in GB."),
            };
            let format = (self.format || must_format(self.mount, p)).then_some(
                if self.mount == Some(Use::Boot) {
                    Fs::Ext4
                } else {
                    self.fs
                },
            );
            if format.is_some() && holds_something(p) && self.typed.trim() != hand::short(&p.path) {
                self.note = Some((
                    "confirm",
                    format!("Type {} to lose what is on it.", hand::short(&p.path)),
                ));
                return;
            }
            let change =
                (shrink.is_some() || format.is_some() || self.mount.is_some()).then(|| {
                    Change::Set {
                        part: part_ref(g.disk, p),
                        shrink_mib: shrink,
                        format,
                        mount: self.mount,
                        typed: if format.is_some() {
                            hand::short(&p.path).to_string()
                        } else {
                            String::new()
                        },
                    }
                });
            match (at, change) {
                (Some(i), Some(c)) => changes[i] = c,
                (Some(i), None) => {
                    changes.remove(i);
                }
                (None, Some(c)) => changes.push(c),
                (None, None) => return,
            }
        }
        if self.commit(g, changes) {
            self.select(g, item.start);
        }
    }

    /// "Create partition" in free space.
    pub fn create(&mut self, g: Ground) {
        self.note = None;
        let found = self.preview(g);
        let Some(item) = self.chosen(&found).filter(|i| i.free).cloned() else {
            return;
        };
        let Some(mount) = self.mount else {
            return self.refuse("no-use", "Choose what the partition is for.");
        };
        let Some(size) = self.size.trim().parse::<u64>().ok().filter(|s| *s > 0) else {
            return self.refuse("size", "Type a size in GB.");
        };
        // The whole of it, when that is what was asked.
        let mib = if size >= g.gib(item.sectors) {
            g.mib(item.sectors)
        } else {
            size * 1024
        };
        let mut changes = self.changes.clone();
        changes.push(Change::Create {
            start: item.start,
            mib,
            mount,
            fs: if mount == Use::Boot {
                Fs::Ext4
            } else {
                self.fs
            },
        });
        if self.commit(g, changes) {
            self.select(g, item.start);
        }
    }

    /// "Delete partition": a new one goes at once, an old one asks its name.
    pub fn delete(&mut self, g: Ground) {
        self.note = None;
        let found = self.preview(g);
        let Some(item) = self.chosen(&found).cloned() else {
            return;
        };
        let mut changes = self.changes.clone();
        if let Some(n) = item.change {
            changes.remove(n);
        } else if let Some(p) = g.part(&item) {
            if let Some(r) = hand::protected(g.disk, p) {
                self.note = Some((r.code, r.message));
                return;
            }
            if !self.asking {
                self.asking = true;
                self.typed.clear();
                return;
            }
            if self.typed.trim() != hand::short(&p.path) {
                return;
            }
            if let Some(i) = self.of(&p.path) {
                changes.remove(i);
            }
            changes.push(Change::Delete {
                part: part_ref(g.disk, p),
                typed: self.typed.trim().to_string(),
            });
        }
        if self.commit(g, changes) {
            // The free space it left is chosen.
            let found = self.preview(g);
            let free = found
                .items
                .iter()
                .find(|i| i.free && i.start <= item.start && i.start + i.sectors > item.start);
            self.select(g, free.map_or(item.start, |i| i.start));
        }
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    pub fn undo(&mut self, g: Ground) {
        if let Some(before) = self.undo.pop() {
            self.changes = before;
            self.select(g, self.sel);
        }
    }

    pub fn start_again(&mut self, g: Ground) {
        if !self.changes.is_empty() {
            self.undo.push(std::mem::take(&mut self.changes));
        }
        self.select(g, 0);
    }

    pub fn suggest(&mut self, g: Ground) {
        match hand::suggest(g.probe, g.disk, g.encrypt) {
            Ok(changes) => {
                if self.commit(g, changes) {
                    self.select(g, self.sel);
                }
            }
            Err(r) => self.note = Some((r.code, r.message)),
        }
    }
}

pub fn use_name(u: Option<Use>, lang: Lang) -> &'static str {
    let (en, ta) = match u {
        None => ("Leave as it is", "அப்படியே விடு"),
        Some(Use::Root) => ("NexusOS system ( / )", "NexusOS அமைப்பு ( / )"),
        Some(Use::Home) => ("Home files ( /home )", "பயனர் கோப்புகள் ( /home )"),
        Some(Use::Boot) => ("Boot files ( /boot )", "தொடக்கக் கோப்புகள் ( /boot )"),
        Some(Use::Swap) => ("Swap", "Swap"),
        Some(Use::Data) => ("Other files ( /data )", "பிற கோப்புகள் ( /data )"),
    };
    if lang == Lang::Tamil { ta } else { en }
}

/// The name on a piece of the disk.
pub fn piece_name(g: Ground, i: &Item, lang: Lang) -> String {
    let t = |en: &str, ta: &str| if lang == Lang::Tamil { ta } else { en }.to_string();
    if i.free {
        return t("Free", "காலி");
    }
    match (i.auto, i.new, i.mount) {
        (Some(Auto::Esp), ..) => t("EFI", "EFI"),
        (Some(Auto::BiosBoot), ..) => t("BIOS boot", "BIOS boot"),
        (_, true, Some(Use::Root)) => "NexusOS".into(),
        (_, true, Some(Use::Home)) => t("Home", "பயனர்"),
        (_, true, Some(Use::Boot)) => t("Boot", "Boot"),
        (_, true, Some(Use::Swap)) => "Swap".into(),
        (_, true, _) => t("Data", "தரவு"),
        _ => match g.part(i) {
            Some(p) if p.esp.is_some() => "EFI".into(),
            Some(p) if p.windows => p.windows_name.clone().unwrap_or_else(|| "Windows".into()),
            Some(p) => hand::name_of(g.disk, p),
            None => String::new(),
        },
    }
}

/// One line of "What will change", and whether something is lost by it.
pub fn line(what: &What, lang: Lang) -> (bool, String) {
    if lang == Lang::English {
        return (what.loses(), what.english());
    }
    let size = |b: &u64| crate::model::size(*b);
    let words = match what {
        What::Delete { path, name, bytes } => format!(
            "{path} ({name}, {}) அழிக்கப்படும். அதிலுள்ள அனைத்தும் போய்விடும்.",
            size(bytes)
        ),
        What::Shrink {
            path,
            name,
            from,
            to,
        } => format!(
            "{path} இலுள்ள {name} சிறிதாகும்: {} -> {}. கோப்புகள் நீங்காது.",
            size(from),
            size(to)
        ),
        What::Format {
            path,
            name,
            fs,
            mount,
        } => format!(
            "{path} ({name}) வடிவமைக்கப்படும் ({}), {}. அதன் உள்ளடக்கம் போய்விடும்.",
            fs.name(),
            use_name(*mount, lang)
        ),
        What::Use { path, name, mount } => format!(
            "{path} ({name}) பயன்படும்: {}. கோப்புகள் அப்படியே இருக்கும்.",
            use_name(Some(*mount), lang)
        ),
        What::New { mount, bytes, .. } => format!(
            "புதிய பகிர்வு: {}, {}.",
            use_name(Some(*mount), lang),
            size(bytes)
        ),
        What::Auto { auto, bytes } => {
            let what = match auto {
                Auto::BiosBoot => "BIOS boot",
                Auto::Esp => "EFI",
                Auto::Boot => "/boot",
            };
            format!(
                "தொடங்குவதற்குத் தேவையான {what} பகிர்வும் ({}) உருவாகும்.",
                size(bytes)
            )
        }
        What::Esp { path } => {
            format!("EFI பகிர்வு {path} வடிவமைக்கப்படாது; எங்கள் கோப்புகள் மட்டும் சேரும்.")
        }
    };
    (what.loses(), words)
}

/// The planner's refusal in Tamil, by its code; English keeps its own words.
pub fn why(code: &str, english: &str, lang: Lang) -> String {
    if lang == Lang::English {
        return english.to_string();
    }
    match code {
        "no-root" => "NexusOS அமைப்புக்கு ஒரு பகிர்வைத் தேர்ந்தெடுக்கவும்.",
        "protected" => "இந்தப் பகிர்வு பாதுகாக்கப்பட்டது; அப்படியே விடப்படும்.",
        "confirm" => "உள்ளடக்கத்தை இழக்க, பகிர்வின் பெயரைத் தட்டச்சு செய்யவும்.",
        "too-small" => "பகிர்வு மிகச் சிறியது.",
        "size" => "அந்த அளவு பொருந்தாது.",
        "same-use" => "அந்தப் பயன்பாட்டுக்கு ஏற்கனவே ஒரு பகிர்வு உள்ளது.",
        "no-room" | "no-space" | "no-boot-room" => "போதிய காலி இடம் இல்லை.",
        "on-battery" => "மின்னூட்டியை இணைக்கவும்.",
        "bitlocker" => "BitLocker இயங்குகிறது; Windows-இலேயே சிறிதாக்கவும்.",
        "hibernated" | "dirty" | "damaged" => "Windows-ஐத் தொடங்கி, முறையாக அணைக்கவும்.",
        "linux-hibernated" | "linux-damaged" => "அந்த Linux-ஐத் தொடங்கி, முறையாக அணைக்கவும்.",
        "cannot-shrink" => "இதை இங்கு சிறிதாக்க இயலாது.",
        "cannot-keep" | "holds-system" | "subvolumes" | "must-format" => {
            "இந்தப் பயன்பாட்டுக்கு இதை வடிவமைக்க வேண்டும்."
        }
        "mbr-full" => "இந்த (MBR) வட்டில் 4 பகிர்வுகள் மட்டுமே இருக்கலாம்.",
        "mbr-logical" => "இந்த (MBR) வட்டில் logical பகிர்வுகள் உள்ளன; இங்கு மாற்ற இயலாது.",
        "home-owner" => "பழைய பயனர் கோப்புறை வேறொருவருடையது; வேறு கணக்குப் பெயர் தரவும்.",
        "boot-ext4" => "/boot எப்போதும் ext4.",
        _ => english,
    }
    .to_string()
}
