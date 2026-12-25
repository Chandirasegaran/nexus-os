//! What root does for the boot menu. The machine is reached through [`Tools`]
//! and [`Paths`], so that every refusal can be tried without one.
//!
//! The rule above all others: whatever goes wrong, the old menu stays.

use super::{
    Choices, Entry, Found, Kind, LAST, Look, State, VERSION, firmware,
    menu::{Listed, Menu},
    valid_key,
};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    io::Write,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
};

pub struct Paths {
    /// `/boot`.
    pub boot: PathBuf,
    /// `/etc/nexus`.
    pub etc: PathBuf,
    /// `/var/lib/nexus/boot`.
    pub state: PathBuf,
    /// `/etc/default`.
    pub default: PathBuf,
}

impl Paths {
    pub fn system() -> Self {
        Self {
            boot: "/boot".into(),
            etc: "/etc/nexus".into(),
            state: "/var/lib/nexus/boot".into(),
            default: "/etc/default".into(),
        }
    }

    fn cfg(&self) -> PathBuf {
        self.boot.join("grub/grub.cfg")
    }

    fn choices(&self) -> PathBuf {
        self.etc.join("boot.json")
    }

    fn cache(&self) -> PathBuf {
        self.state.join("entries.json")
    }
}

pub trait Tools {
    /// Debian's own `grub-mkconfig -o out`.
    fn mkconfig(&self, out: &Path) -> Result<(), String>;
    fn script_check(&self, file: &Path) -> Result<(), String>;
    /// Whether GRUB can write its environment file on this computer.
    fn writes(&self) -> bool;
    fn uefi(&self) -> bool;
    fn efibootmgr(&self, args: &[&str]) -> Result<String, String>;
    fn set_next(&self, key: &str) -> Result<(), String>;
    /// The partition identifier of the EFI System Partition we start from.
    fn esp(&self) -> Option<String>;
    /// A GRUB font of twice the size, written to `out`.
    fn large_font(&self, out: &Path) -> Result<(), String>;
}

#[derive(Debug, Clone, PartialEq)]
pub enum Stored {
    Absent,
    Unreadable(String),
    Good(Choices),
}

pub fn stored(paths: &Paths) -> Stored {
    match fs::read_to_string(paths.choices()) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Stored::Absent,
        Err(e) => Stored::Unreadable(e.to_string()),
        Ok(text) => Choices::read(&text).map_or_else(Stored::Unreadable, Stored::Good),
    }
}

fn menu_now(paths: &Paths) -> Result<Menu, String> {
    let text =
        fs::read_to_string(paths.cfg()).map_err(|e| format!("The menu cannot be read: {e}"))?;
    Menu::parse(&text)
}

#[derive(Serialize, Deserialize)]
struct Cached {
    key: String,
    title: String,
    kind: Kind,
}

/// Every system, hidden ones too: the menu that was last built from them is
/// remembered beside the one that leaves some out.
fn all(paths: &Paths, menu: &Menu, applied: bool) -> Vec<Listed> {
    let cached = || -> Option<Vec<Listed>> {
        let text = fs::read_to_string(paths.cache()).ok()?;
        let list: Vec<Cached> = serde_json::from_str(&text).ok()?;
        Some(
            list.into_iter()
                .map(|c| Listed {
                    key: c.key,
                    title: c.title,
                    kind: c.kind,
                })
                .collect(),
        )
    };
    applied
        .then(cached)
        .flatten()
        .filter(|l| !l.is_empty())
        .unwrap_or_else(|| menu.entries())
}

/// `GRUB_X=value` in the settings of update-grub; the last one counts.
fn grub_setting(paths: &Paths, name: &str) -> Option<String> {
    let mut files = vec![paths.default.join("grub")];
    let mut more: Vec<PathBuf> = fs::read_dir(paths.default.join("grub.d"))
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "cfg"))
        .collect();
    more.sort();
    files.extend(more);
    files
        .iter()
        .filter_map(|f| fs::read_to_string(f).ok())
        .flat_map(|t| {
            t.lines()
                .filter_map(|l| l.trim().strip_prefix(name)?.strip_prefix('='))
                .map(|v| v.trim().trim_matches(['"', '\'']).to_owned())
                .collect::<Vec<_>>()
        })
        .last()
}

/// The menu as it is, read as the first choices: applying them unchanged
/// changes nothing a person would notice.
pub fn first(paths: &Paths, entries: &[Listed]) -> Choices {
    let style = grub_setting(paths, "GRUB_TIMEOUT_STYLE").unwrap_or_default();
    let timeout = if matches!(style.as_str(), "hidden" | "countdown") {
        0
    } else {
        grub_setting(paths, "GRUB_TIMEOUT")
            .and_then(|t| t.parse::<i32>().ok())
            .map_or(5, |t| t.clamp(-1, 60))
    };
    let wanted = grub_setting(paths, "GRUB_DEFAULT").unwrap_or_default();
    let default = if wanted == "saved" {
        LAST.to_owned()
    } else {
        let found = match wanted.parse::<usize>() {
            Ok(at) => entries.get(at),
            Err(_) => entries
                .iter()
                .find(|e| e.key == wanted || e.title == wanted),
        };
        found
            .filter(|e| e.kind != Kind::Nexus)
            .map(|e| e.key.clone())
            .unwrap_or_default()
    };
    Choices {
        version: VERSION,
        order: entries.iter().map(|e| e.key.clone()).collect(),
        default,
        timeout,
        older: true,
        ..Choices::default()
    }
}

/// The firmware's entry that starts NexusOS from our partition.
fn ours(esp: Option<&str>, entries: &[(String, String, String)]) -> Option<String> {
    let esp = esp?.to_lowercase();
    entries
        .iter()
        .find(|(_, label, path)| label == "NexusOS" && path.to_lowercase().contains(&esp))
        .map(|e| e.0.clone())
}

fn windows_loader(entries: &[(String, String, String)]) -> Option<&str> {
    entries
        .iter()
        .find(|(_, label, _)| label == "Windows Boot Manager")
        .map(|e| e.0.as_str())
}

pub fn state(paths: &Paths, tools: &dyn Tools) -> Result<State, String> {
    let menu = menu_now(paths)?;
    let stored = stored(paths);
    let applied = matches!(stored, Stored::Good(_));
    let listed = all(paths, &menu, applied);
    let unreadable = matches!(stored, Stored::Unreadable(_));
    let choices = match stored {
        Stored::Good(c) => c,
        _ => first(paths, &listed),
    };
    let (writes, uefi) = (tools.writes(), tools.uefi());
    let (order, boot) = if uefi {
        firmware(&tools.efibootmgr(&[]).unwrap_or_default())
    } else {
        Default::default()
    };
    let in_menu = menu.entries();
    let entries = listed
        .into_iter()
        .map(|e| {
            let restart = e.kind != Kind::Nexus
                && in_menu.iter().any(|m| m.key == e.key)
                && (writes
                    || (uefi
                        && (e.kind == Kind::Firmware
                            || (e.kind == Kind::Windows && windows_loader(&boot).is_some()))));
            Entry {
                key: e.key,
                title: e.title,
                kind: e.kind,
                restart,
            }
        })
        .collect();
    let first_id = order.first();
    let first = first_id.and_then(|id| boot.iter().find(|e| &e.0 == id).map(|e| e.1.clone()));
    let nexus_first =
        first_id.is_some() && first_id == ours(tools.esp().as_deref(), &boot).as_ref();
    Ok(State {
        entries,
        choices,
        applied,
        unreadable,
        writes,
        uefi,
        first,
        nexus_first,
    })
}

/// Writes `data` beside `path`, has the disk keep it and puts it in place.
fn write_whole(path: &Path, data: &[u8], mode: u32) -> Result<(), String> {
    let text = |e: std::io::Error| format!("{}: {e}", path.display());
    let dir = path.parent().ok_or("no folder")?;
    let tmp = path.with_extension("nexus-tmp");
    let done = (|| {
        let mut file = fs::File::create(&tmp)?;
        // First, so that nobody reads a menu that is not for everybody.
        file.set_permissions(fs::Permissions::from_mode(mode))?;
        file.write_all(data)?;
        file.sync_all()?;
        fs::rename(&tmp, path)?;
        fs::File::open(dir)?.sync_all()
    })();
    if done.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    done.map_err(text)
}

/// The boot screen's theme once more with larger text: `large.pf2` and
/// `menu-large.txt` beside it, which the end of the menu asks for.
fn large(paths: &Paths, tools: &dyn Tools) -> Result<(), String> {
    let dir = paths.boot.join("grub/themes/nexus");
    let theme = fs::read_to_string(dir.join("menu.txt"))
        .map_err(|_| "Large text needs the accent look's theme, which is not there")?;
    let font = dir.join("large.pf2");
    if !font.is_file() {
        let new = dir.join("large.pf2.new");
        tools.large_font(&new)?;
        fs::rename(&new, &font).map_err(|e| format!("The large font: {e}"))?;
    }
    write_whole(
        &dir.join("menu-large.txt"),
        larger(&theme).as_bytes(),
        0o644,
    )
}

/// The theme with larger text, which needs the room: no mark, and the list
/// over most of the screen. `nexus-splash` writes the same when the colours
/// change (`crates/nexus-splash/src/grub.rs`).
fn larger(theme: &str) -> String {
    theme
        .lines()
        .filter(|l| !l.starts_with("+ image"))
        .map(|l| match (l.find("left = "), l.find("item_color")) {
            (Some(from), Some(to)) if l.starts_with("+ boot_menu") && from < to => format!(
                "{}left = 8% top = 8% width = 84% height = 80% {}\n",
                &l[..from],
                l[to..].replace(
                    "item_height = 26",
                    "item_height = 42 item_font = \"NexusLarge Regular 32\""
                )
            ),
            _ => format!("{l}\n"),
        })
        .collect()
}

/// Builds the menu beside the old one, checks it and swaps it in. With
/// `choices` it is in the person's order, without it is Debian's standard.
pub fn build(paths: &Paths, tools: &dyn Tools, choices: Option<&Choices>) -> Result<(), String> {
    let cfg = paths.cfg();
    let standard = cfg.with_file_name("grub.cfg.nexus-std");
    let new = cfg.with_file_name("grub.cfg.nexus-new");
    let clean = || {
        for f in [&standard, &new] {
            let _ = fs::remove_file(f);
            let _ = fs::remove_file(f.with_file_name(format!(
                "{}.new",
                f.file_name().unwrap_or_default().to_string_lossy()
            )));
        }
    };
    clean();
    let done = (|| {
        tools.mkconfig(&standard)?;
        let text = fs::read_to_string(&standard).map_err(|e| format!("The new menu: {e}"))?;
        let menu = Menu::parse(&text)?;
        let wanted = match choices {
            Some(c) => menu.render(c)?,
            None => text.clone(),
        };
        let mode = fs::metadata(&cfg).map_or(0o444, |m| m.permissions().mode() & 0o777);
        // Never a reason to lose the order: without it the text stays small.
        if choices.is_some_and(|c| c.large)
            && let Err(e) = large(paths, tools)
        {
            eprintln!("nexus-system-helper: {e}");
        }
        write_whole(&new, wanted.as_bytes(), 0o600)?;
        tools.script_check(&new)?;
        Menu::parse(&wanted)?.check(|name| {
            fs::metadata(paths.boot.join(name)).is_ok_and(|m| m.is_file() && m.len() > 0)
        })?;
        if let Ok(old) = fs::read(&cfg) {
            write_whole(&cfg.with_file_name("grub.cfg.before"), &old, mode)?;
        }
        fs::set_permissions(&new, fs::Permissions::from_mode(mode))
            .map_err(|e| format!("The new menu: {e}"))?;
        fs::rename(&new, &cfg).map_err(|e| format!("The new menu: {e}"))?;
        if let Some(dir) = cfg.parent() {
            let _ = fs::File::open(dir).and_then(|d| d.sync_all());
        }
        // Only for the page: a failure here leaves a good menu.
        let cached: Vec<Cached> = menu
            .entries()
            .into_iter()
            .map(|e| Cached {
                key: e.key,
                title: e.title,
                kind: e.kind,
            })
            .collect();
        let _ = fs::create_dir_all(&paths.state);
        if let Ok(json) = serde_json::to_vec(&cached) {
            let _ = write_whole(&paths.cache(), &json, 0o644);
        }
        Ok(())
    })();
    clean();
    done
}

/// What `update-grub` does once choices exist. `Err` leaves the menu to
/// Debian's `grub-mkconfig`, which makes the standard one.
pub fn update(paths: &Paths, tools: &dyn Tools) -> Result<(), String> {
    match stored(paths) {
        Stored::Good(c) => build(paths, tools, Some(&c)),
        Stored::Absent => Err("no choices: the standard menu".into()),
        Stored::Unreadable(e) => Err(format!("the standard menu is made: {e}")),
    }
}

pub fn apply(paths: &Paths, tools: &dyn Tools, json: &str) -> Result<(), String> {
    let choices = Choices::read(json)?;
    let menu = menu_now(paths)?;
    let nexus = menu
        .nexus_key()
        .ok_or("The menu has no NexusOS entry; nothing was changed")?;
    if choices.hidden.iter().any(|k| k == nexus) {
        return Err("NexusOS cannot be hidden".into());
    }
    if choices.hidden.contains(&choices.default) {
        return Err("A hidden system cannot be started by default".into());
    }
    if choices.default == LAST && !tools.writes() {
        return Err("This computer cannot remember what was started last".into());
    }
    if choices.large && choices.look == Look::Accent {
        large(paths, tools)?;
    }
    fs::create_dir_all(&paths.etc).map_err(|e| e.to_string())?;
    let file = paths.choices();
    let pending = file.with_extension("json.new");
    let text = serde_json::to_vec_pretty(&choices).map_err(|e| e.to_string())?;
    write_whole(&pending, &text, 0o644)?;
    let done = build(paths, tools, Some(&choices)).and_then(|()| {
        if let Ok(old) = fs::read(&file) {
            write_whole(&file.with_extension("json.before"), &old, 0o644)?;
        }
        fs::rename(&pending, &file).map_err(|e| format!("The choices: {e}"))?;
        let _ = fs::File::open(&paths.etc).and_then(|d| d.sync_all());
        Ok(())
    });
    let _ = fs::remove_file(&pending);
    done
}

/// The standard menu again, and no choices.
pub fn restore(paths: &Paths, tools: &dyn Tools) -> Result<(), String> {
    let file = paths.choices();
    let before = file.with_extension("json.before");
    let had = fs::rename(&file, &before).is_ok();
    let done = build(paths, tools, None);
    if done.is_err() && had {
        let _ = fs::rename(&before, &file);
    }
    done
}

/// Have the next start, and only that one, go to `key`. `Ok("firmware")`
/// leaves it to the caller to ask for the firmware's settings.
pub fn restart_into(paths: &Paths, tools: &dyn Tools, key: &str) -> Result<&'static str, String> {
    if !valid_key(key) {
        return Err("No such entry".into());
    }
    let menu = menu_now(paths)?;
    let entry = menu
        .entries()
        .into_iter()
        .find(|e| e.key == key)
        .ok_or("That system is not in the menu")?;
    if tools.writes() {
        tools.set_next(key)?;
        return Ok("");
    }
    if tools.uefi() {
        match entry.kind {
            Kind::Firmware => return Ok("firmware"),
            Kind::Windows => {
                let (_, boot) = firmware(&tools.efibootmgr(&[])?);
                if let Some(id) = windows_loader(&boot) {
                    tools.efibootmgr(&["--quiet", "--bootnext", id])?;
                    return Ok("");
                }
            }
            _ => {}
        }
    }
    Err("This computer cannot restart into that system from here".into())
}

/// Moves our entry to the front of the firmware's order. Nothing is deleted.
pub fn put_first(tools: &dyn Tools) -> Result<(), String> {
    if !tools.uefi() {
        return Err("This computer has no UEFI order".into());
    }
    let (order, boot) = firmware(&tools.efibootmgr(&[])?);
    let id =
        ours(tools.esp().as_deref(), &boot).ok_or("The firmware has no entry for this NexusOS")?;
    if order.first() == Some(&id) {
        return Ok(());
    }
    let mut new = vec![id.clone()];
    new.extend(order.into_iter().filter(|o| *o != id));
    tools.efibootmgr(&["--quiet", "--bootorder", &new.join(",")])?;
    Ok(())
}

/// What a scan found against what the menu has; `gone` is only said of what
/// a scan could have found.
pub fn compare(found: &mut Vec<Found>, known: &[Entry]) {
    for f in found.iter_mut() {
        f.status = if known.iter().any(|e| e.key == f.key) {
            "here"
        } else {
            "new"
        }
        .into();
    }
    let gone: Vec<Found> = known
        .iter()
        .filter(|e| e.key.starts_with("osprober-") && !found.iter().any(|f| f.key == e.key))
        .map(|e| Found {
            key: e.key.clone(),
            name: e.title.clone(),
            kind: e.kind,
            status: "gone".into(),
        })
        .collect();
    found.extend(gone);
}

#[cfg(test)]
mod tests {
    use super::{
        super::menu::tests::{DEBIAN, MENU, NEXUS, WINDOWS},
        *,
    };
    use std::cell::RefCell;

    struct Fake {
        menu: RefCell<Result<String, String>>,
        check: bool,
        writes: bool,
        uefi: bool,
        order: &'static str,
        did: RefCell<Vec<String>>,
    }

    impl Default for Fake {
        fn default() -> Self {
            Self {
                menu: RefCell::new(Ok(MENU.into())),
                check: true,
                writes: true,
                uefi: true,
                order: "0001,0004",
                did: RefCell::default(),
            }
        }
    }

    impl Tools for Fake {
        fn mkconfig(&self, out: &Path) -> Result<(), String> {
            let text = self.menu.borrow().clone()?;
            fs::write(out, text).map_err(|e| e.to_string())
        }
        fn script_check(&self, _: &Path) -> Result<(), String> {
            self.check.then_some(()).ok_or("syntax error".into())
        }
        fn writes(&self) -> bool {
            self.writes
        }
        fn uefi(&self) -> bool {
            self.uefi
        }
        fn efibootmgr(&self, args: &[&str]) -> Result<String, String> {
            if args.is_empty() {
                return Ok(format!(
                    "BootOrder: {}\nBoot0001* Windows Boot Manager\tHD(1,GPT,aaa)/w\nBoot0004* NexusOS\tHD(1,GPT,BBB)/n\n",
                    self.order
                ));
            }
            self.did.borrow_mut().push(args.join(" "));
            Ok(String::new())
        }
        fn set_next(&self, key: &str) -> Result<(), String> {
            self.did.borrow_mut().push(format!("next {key}"));
            Ok(())
        }
        fn esp(&self) -> Option<String> {
            Some("bbb".into())
        }
        fn large_font(&self, out: &Path) -> Result<(), String> {
            fs::write(out, "font").map_err(|e| e.to_string())
        }
    }

    struct Dir(PathBuf);

    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn machine(name: &str) -> (Dir, Paths) {
        let root = std::env::temp_dir().join(format!("nexus-boot-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        for d in ["boot/grub", "etc", "state", "default"] {
            fs::create_dir_all(root.join(d)).unwrap();
        }
        for f in [
            "vmlinuz-7.3.8+deb13-amd64",
            "initrd.img-7.3.8+deb13-amd64",
            "nexus-splash.img",
        ] {
            fs::write(root.join("boot").join(f), "x").unwrap();
        }
        fs::write(root.join("boot/grub/grub.cfg"), MENU).unwrap();
        fs::write(
            root.join("default/grub"),
            "GRUB_DEFAULT=0\nGRUB_TIMEOUT_STYLE=menu\nGRUB_TIMEOUT=5\n",
        )
        .unwrap();
        let paths = Paths {
            boot: root.join("boot"),
            etc: root.join("etc"),
            state: root.join("state"),
            default: root.join("default"),
        };
        (Dir(root), paths)
    }

    fn json(change: impl Fn(&mut Choices)) -> String {
        let mut c = Choices {
            version: VERSION,
            order: vec![WINDOWS.into(), NEXUS.into()],
            timeout: 7,
            older: true,
            ..Choices::default()
        };
        change(&mut c);
        serde_json::to_string(&c).unwrap()
    }

    /// The menu, the choices and the folder are as before.
    fn untouched(paths: &Paths) {
        assert_eq!(fs::read_to_string(paths.cfg()).unwrap(), MENU);
        assert!(!paths.choices().exists());
        let left: Vec<_> = fs::read_dir(paths.boot.join("grub"))
            .unwrap()
            .flatten()
            .map(|e| e.file_name())
            .collect();
        assert_eq!(left, ["grub.cfg"]);
        assert_eq!(fs::read_dir(&paths.etc).unwrap().count(), 0);
    }

    #[test]
    fn the_present_menu_is_the_first_state() {
        let (_d, paths) = machine("first");
        let state = state(&paths, &Fake::default()).unwrap();
        assert!(!state.applied && !state.unreadable);
        assert_eq!(state.entries.len(), 5);
        assert_eq!(state.choices.timeout, 5);
        assert_eq!(state.choices.default, "");
        assert_eq!(state.first.as_deref(), Some("Windows Boot Manager"));
        assert!(!state.nexus_first);
        assert!(!state.entries[0].restart, "this system is just a restart");
        assert!(state.entries[1].restart);
    }

    #[test]
    fn apply_orders_the_menu_and_keeps_the_old_one() {
        let (_d, paths) = machine("apply");
        let tools = Fake::default();
        apply(&paths, &tools, &json(|c| c.hidden = vec![DEBIAN.into()])).unwrap();
        let cfg = fs::read_to_string(paths.cfg()).unwrap();
        assert!(cfg.find("Windows Boot Manager").unwrap() < cfg.find("'NexusOS").unwrap());
        assert!(!cfg.contains("Debian"));
        assert_eq!(
            fs::read_to_string(paths.cfg().with_file_name("grub.cfg.before")).unwrap(),
            MENU
        );
        // The hidden one is still listed, to be shown again.
        let state = state(&paths, &tools).unwrap();
        assert!(state.applied);
        assert!(state.entries.iter().any(|e| e.key == DEBIAN && !e.restart));
        // A new kernel: update-grub applies the same order.
        *tools.menu.borrow_mut() = Ok(MENU.replace("Linux 7.3.8", "Linux 7.4.0"));
        update(&paths, &tools).unwrap();
        let cfg = fs::read_to_string(paths.cfg()).unwrap();
        assert!(cfg.contains("Linux 7.4.0") && !cfg.contains("Debian"));
        restore(&paths, &tools).unwrap();
        assert!(!paths.choices().exists());
        assert!(fs::read_to_string(paths.cfg()).unwrap().contains("Debian"));
        assert!(update(&paths, &tools).is_err(), "left to Debian's script");
    }

    #[test]
    fn large_text_needs_the_theme() {
        let (_d, paths) = machine("large");
        let tools = Fake::default();
        let request = json(|c| c.large = true);
        assert!(apply(&paths, &tools, &request).is_err());
        untouched(&paths);
        let dir = paths.boot.join("grub/themes/nexus");
        fs::create_dir_all(&dir).unwrap();
        fs::write(
            dir.join("menu.txt"),
            "+ image { left = 1 }\n+ boot_menu { left = 50%-280 top = 9 width = 560 height = 9 item_color = \"#fff\" item_height = 26 }\n",
        )
        .unwrap();
        apply(&paths, &tools, &request).unwrap();
        assert!(dir.join("large.pf2").is_file());
        let theme = fs::read_to_string(dir.join("menu-large.txt")).unwrap();
        assert_eq!(
            theme,
            "+ boot_menu { left = 8% top = 8% width = 84% height = 80% item_color = \"#fff\" item_height = 42 item_font = \"NexusLarge Regular 32\" }\n"
        );
    }

    #[test]
    fn a_failed_apply_changes_nothing() {
        let (_d, paths) = machine("refuse");
        let good = json(|_| {});
        for spoil in ["bad choices", "hide nexus", "hidden default", "last"] {
            let tools = Fake {
                writes: false,
                ..Fake::default()
            };
            let request = match spoil {
                "bad choices" => json(|c| c.timeout = 99),
                "hide nexus" => json(|c| c.hidden = vec![NEXUS.into()]),
                "hidden default" => json(|c| {
                    c.hidden = vec![WINDOWS.into()];
                    c.default = WINDOWS.into();
                }),
                _ => json(|c| c.default = LAST.into()),
            };
            assert!(apply(&paths, &tools, &request).is_err(), "{spoil}");
            untouched(&paths);
        }
        // grub-mkconfig fails (a full /boot), the script check fails, or the
        // new menu has no NexusOS or names a kernel that is not there.
        let broken = [
            Err("No space left on device".to_owned()),
            Ok("menuentry 'x' {\n".to_owned()),
            Ok(MENU.replace("gnulinux-simple-", "other-")),
            Ok(MENU.replace("/boot/vmlinuz-7.3.8", "/boot/vmlinuz-9.9.9")),
        ];
        for menu in broken {
            let tools = Fake {
                menu: RefCell::new(menu),
                ..Fake::default()
            };
            assert!(apply(&paths, &tools, &good).is_err());
            untouched(&paths);
        }
        let tools = Fake {
            check: false,
            ..Fake::default()
        };
        assert!(apply(&paths, &tools, &good).is_err());
        untouched(&paths);
        // A menu on disk without NexusOS is not one to reorder.
        fs::write(paths.cfg(), "set timeout=1\n").unwrap();
        assert!(apply(&paths, &Fake::default(), &good).is_err());
    }

    #[test]
    fn unreadable_choices_give_the_standard_menu() {
        let (_d, paths) = machine("unreadable");
        for bad in ["{", "{\"version\":1,\"timeout\":900}", ""] {
            fs::write(paths.choices(), bad).unwrap();
            assert!(update(&paths, &Fake::default()).is_err(), "{bad}");
            let state = state(&paths, &Fake::default()).unwrap();
            assert!(state.unreadable && !state.applied);
        }
        restore(&paths, &Fake::default()).unwrap();
        assert_eq!(fs::read_to_string(paths.cfg()).unwrap(), MENU);
    }

    #[test]
    fn a_failed_restore_keeps_the_choices() {
        let (_d, paths) = machine("restore");
        apply(&paths, &Fake::default(), &json(|_| {})).unwrap();
        let cfg = fs::read_to_string(paths.cfg()).unwrap();
        let tools = Fake {
            check: false,
            ..Fake::default()
        };
        assert!(restore(&paths, &tools).is_err());
        assert!(matches!(stored(&paths), Stored::Good(_)));
        assert_eq!(fs::read_to_string(paths.cfg()).unwrap(), cfg);
    }

    #[test]
    fn restart_into_only_what_is_there_and_can_be() {
        let (_d, paths) = machine("restart");
        let tools = Fake::default();
        for bad in ["", "nothing", "a; b", "undo", LAST] {
            assert!(restart_into(&paths, &tools, bad).is_err(), "{bad}");
        }
        assert!(tools.did.borrow().is_empty());
        restart_into(&paths, &tools, WINDOWS).unwrap();
        assert_eq!(*tools.did.borrow(), [format!("next {WINDOWS}")]);
        // Where GRUB cannot write, its next_entry would repeat for ever.
        let tools = Fake {
            writes: false,
            ..Fake::default()
        };
        restart_into(&paths, &tools, WINDOWS).unwrap();
        assert_eq!(*tools.did.borrow(), ["--quiet --bootnext 0001"]);
        assert_eq!(
            restart_into(&paths, &tools, "uefi-firmware"),
            Ok("firmware")
        );
        assert!(restart_into(&paths, &tools, DEBIAN).is_err());
        let bios = Fake {
            writes: false,
            uefi: false,
            ..Fake::default()
        };
        assert!(restart_into(&paths, &bios, WINDOWS).is_err());
        assert!(bios.did.borrow().is_empty());
    }

    #[test]
    fn put_first_moves_one_entry() {
        let tools = Fake::default();
        put_first(&tools).unwrap();
        assert_eq!(*tools.did.borrow(), ["--quiet --bootorder 0004,0001"]);
        let tools = Fake {
            order: "0004,0001",
            ..Fake::default()
        };
        put_first(&tools).unwrap();
        assert!(tools.did.borrow().is_empty());
        let bios = Fake {
            uefi: false,
            ..Fake::default()
        };
        assert!(put_first(&bios).is_err());
    }

    #[test]
    fn a_scan_marks_new_and_gone() {
        let entry = |key: &str| Entry {
            key: key.into(),
            title: key.into(),
            ..Entry::default()
        };
        let mut found = vec![
            Found {
                key: "osprober-efi-1".into(),
                name: "Windows".into(),
                kind: Kind::Windows,
                status: String::new(),
            },
            Found {
                key: "osprober-efi-2".into(),
                name: "Other".into(),
                kind: Kind::Other,
                status: String::new(),
            },
        ];
        compare(
            &mut found,
            &[
                entry("osprober-efi-1"),
                entry("osprober-efi-3"),
                entry("uefi-firmware"),
            ],
        );
        let got: Vec<(&str, &str)> = found
            .iter()
            .map(|f| (f.key.as_str(), f.status.as_str()))
            .collect();
        assert_eq!(
            got,
            [
                ("osprober-efi-1", "here"),
                ("osprober-efi-2", "new"),
                ("osprober-efi-3", "gone")
            ]
        );
    }
}
