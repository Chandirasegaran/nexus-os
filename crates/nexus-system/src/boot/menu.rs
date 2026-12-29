//! Reading a generated `grub.cfg` and writing it again in the person's order.
//! Nothing here touches the machine.
//!
//! The menu is what `grub-mkconfig` made. Its top-level blocks that hold a
//! menu entry are moved, renamed or left out; every other line stays where it
//! is, and the choices that are settings (default, time, look) are added at
//! the end, where GRUB's last word counts.

use super::{Choices, Kind, Look};
use std::collections::HashSet;

/// A top-level block with at least one menu entry in it.
#[derive(Debug, Clone, PartialEq)]
struct Unit {
    lines: Vec<String>,
    /// The `/etc/grub.d` script that wrote it, such as "10_linux".
    section: String,
    key: String,
    title: String,
    /// It starts with `menuentry` or `submenu` itself, not with an `if`.
    bare: bool,
    role: Role,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Role {
    /// Listed on the page and ordered by it.
    Entry(Kind),
    /// Goes along with NexusOS: older kernels.
    Older,
    /// Goes along with NexusOS: "Undo the last update" and "Go back to ...".
    Undo,
    /// Goes along with another Linux: its older kernels.
    Advanced,
}

#[derive(Debug, Clone, PartialEq)]
enum Chunk {
    Text(String),
    Unit(Unit),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Menu {
    chunks: Vec<Chunk>,
}

/// An entry as the page lists it.
#[derive(Debug, Clone, PartialEq)]
pub struct Listed {
    pub key: String,
    pub title: String,
    pub kind: Kind,
}

pub const SAFE_KEY: &str = "nexus-safe-graphics";
const BEGIN: &str = "### BEGIN /etc/grub.d/";
const END: &str = "### END /etc/grub.d/";

/// The first word of `text` as GRUB and a shell read it, and what follows.
fn word(text: &str) -> Option<(String, &str)> {
    let text = text.trim_start();
    let mut out = String::new();
    let mut quote = None;
    let mut chars = text.char_indices();
    while let Some((at, c)) = chars.next() {
        match (quote, c) {
            (None, c) if c.is_whitespace() => return Some((out, &text[at..])),
            (None, '\'' | '"') => quote = Some(c),
            (None, '\\') | (Some('"'), '\\') => out.extend(chars.next().map(|n| n.1)),
            (Some(q), c) if c == q => quote = None,
            (_, c) => out.push(c),
        }
    }
    (quote.is_none() && !text.is_empty()).then_some((out, ""))
}

fn keyword(line: &str) -> Option<&str> {
    let line = line.trim_start();
    ["menuentry", "submenu"]
        .into_iter()
        .find_map(|k| line.strip_prefix(k))
        .filter(|rest| rest.starts_with(char::is_whitespace))
}

fn opens_brace(line: &str) -> bool {
    !line.starts_with('#') && line.ends_with('{')
}

fn one_line(line: &str) -> bool {
    keyword(line).is_some() && line.ends_with('}') && line.contains('{')
}

fn opens_if(line: &str) -> bool {
    line.starts_with("if ") && !(line.ends_with(" fi") || line.ends_with(";fi"))
}

/// The id of the entry on this line.
fn id_of(line: &str) -> Option<String> {
    let mut rest = keyword(line)?;
    while let Some((w, after)) = word(rest) {
        if matches!(
            w.as_str(),
            "$menuentry_id_option" | "${menuentry_id_option}" | "--id"
        ) {
            return word(after).map(|x| x.0);
        }
        rest = after;
    }
    None
}

/// A key made of a title, for entries without an id of their own.
fn slug(title: &str) -> String {
    let s: String = title
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() {
                c.to_ascii_lowercase()
            } else {
                '-'
            }
        })
        .take(60)
        .collect();
    format!("t-{s}")
}

fn unit(lines: Vec<String>, section: &str) -> Option<Unit> {
    let first = lines.iter().find(|l| keyword(l).is_some())?;
    let title = word(keyword(first)?)?.0;
    let id = id_of(first);
    let bare = keyword(&lines[0]).is_some();
    let id_str = id.as_deref().unwrap_or_default();
    let chain = lines
        .iter()
        .any(|l| l.contains("chainloader") && l.contains("systemd-boot"));
    let uuid = lines.iter().find_map(|l| {
        let l = l.trim();
        l.starts_with("search ")
            .then(|| l.split_whitespace().last().unwrap_or_default())
    });
    let windows = title.contains("Windows") || first.contains("--class windows");
    let local = section.starts_with("10_linux") || section.starts_with("20_linux");
    let role = if section.starts_with("11_nexus_undo") || section.starts_with("12_nexus_restore") {
        Role::Undo
    } else if local && id_str.starts_with("gnulinux-simple-") {
        Role::Entry(Kind::Nexus)
    } else if local && id_str.starts_with("gnulinux-advanced-") {
        Role::Older
    } else if id_str.starts_with("osprober-gnulinux-advanced-") {
        Role::Advanced
    } else if id_str == "uefi-firmware" {
        Role::Entry(Kind::Firmware)
    } else if windows {
        Role::Entry(Kind::Windows)
    } else if chain || id_str.starts_with("osprober-gnulinux") {
        Role::Entry(Kind::Linux)
    } else {
        Role::Entry(Kind::Other)
    };
    let key = match (&id, role) {
        // The undo entry has no id of its own; each "Go back" has.
        _ if role == Role::Undo => id.clone().unwrap_or_else(|| "undo".into()),
        (Some(id), _) => id.clone(),
        (None, _) => match uuid.filter(|_| chain) {
            Some(uuid) => format!("chain-{uuid}"),
            None => slug(&title),
        },
    };
    Some(Unit {
        lines,
        section: section.into(),
        key,
        title,
        bare,
        role,
    })
}

impl Menu {
    /// `Err` for anything whose blocks do not close: better left alone.
    pub fn parse(text: &str) -> Result<Menu, String> {
        let mut chunks = Vec::new();
        let mut section = String::new();
        let mut block: Vec<String> = Vec::new();
        let (mut braces, mut ifs) = (0i32, 0i32);
        let mut keys = HashSet::new();
        for line in text.lines() {
            let t = line.trim();
            if block.is_empty() {
                if let Some(s) = t.strip_prefix(BEGIN) {
                    section = s.trim_end_matches(['#', ' ']).to_owned();
                } else if t.starts_with(END) {
                    section.clear();
                }
            }
            let single = one_line(t);
            if !single {
                if opens_brace(t) {
                    braces += 1;
                } else if t == "}" || t.starts_with("} ") {
                    braces -= 1;
                }
                if opens_if(t) {
                    ifs += 1;
                } else if t == "fi" || t.starts_with("fi ") || t.starts_with("fi;") {
                    ifs -= 1;
                }
            }
            if braces < 0 || ifs < 0 {
                return Err("the menu has a block that ends twice".into());
            }
            if block.is_empty() && braces == 0 && ifs == 0 && !single {
                chunks.push(Chunk::Text(line.into()));
                continue;
            }
            block.push(line.into());
            if braces == 0 && ifs == 0 {
                let lines = std::mem::take(&mut block);
                match unit(lines.clone(), &section) {
                    Some(mut u) => {
                        let base = u.key.clone();
                        let mut n = 1;
                        while !keys.insert(u.key.clone()) {
                            n += 1;
                            u.key = format!("{base}#{n}");
                        }
                        chunks.push(Chunk::Unit(u));
                    }
                    None => chunks.extend(lines.into_iter().map(Chunk::Text)),
                }
            }
        }
        if !block.is_empty() {
            return Err("the menu has a block that does not end".into());
        }
        Ok(Menu { chunks })
    }

    fn units(&self) -> impl Iterator<Item = &Unit> {
        self.chunks.iter().filter_map(|c| match c {
            Chunk::Unit(u) => Some(u),
            Chunk::Text(_) => None,
        })
    }

    /// The systems, in the menu's order.
    pub fn entries(&self) -> Vec<Listed> {
        self.units()
            .filter(|u| u.key != SAFE_KEY)
            .filter_map(|u| match u.role {
                Role::Entry(kind) => Some(Listed {
                    key: u.key.clone(),
                    title: u.title.clone(),
                    kind,
                }),
                _ => None,
            })
            .collect()
    }

    fn nexus(&self) -> Option<&Unit> {
        self.units()
            .find(|u| u.role == Role::Entry(Kind::Nexus) && u.bare)
    }

    pub fn nexus_key(&self) -> Option<&str> {
        self.nexus().map(|u| u.key.as_str())
    }

    /// Whether NexusOS is there to be started: its own entry at the top
    /// level, naming a kernel and initrds that `has` finds.
    pub fn check(&self, has: impl Fn(&str) -> bool) -> Result<(), String> {
        let unit = self.nexus().ok_or("the new menu has no NexusOS entry")?;
        let file = |path: &str| path.rsplit('/').next().unwrap_or_default().to_owned();
        let args = |name: &str| {
            unit.lines.iter().find_map(|l| {
                let mut words = l.split_whitespace();
                (words.next() == Some(name)).then(|| words.collect::<Vec<_>>())
            })
        };
        let kernel = args("linux")
            .and_then(|a| a.first().map(|p| file(p)))
            .ok_or("the NexusOS entry starts no kernel")?;
        let initrds = args("initrd")
            .filter(|a| !a.is_empty())
            .ok_or("the NexusOS entry has no initrd")?;
        for name in std::iter::once(kernel).chain(initrds.iter().map(|p| file(p))) {
            if !has(&name) {
                return Err(format!("{name} is not in /boot"));
            }
        }
        Ok(())
    }

    /// The menu with `choices` applied. NexusOS is always in it.
    pub fn render(&self, choices: &Choices) -> Result<String, String> {
        let nexus = self
            .nexus_key()
            .ok_or("there is no NexusOS entry to keep")?
            .to_owned();
        let listed = self.entries();
        let keys: Vec<(&str, Kind)> = listed.iter().map(|e| (e.key.as_str(), e.kind)).collect();
        let order = arrange(&choices.order, &keys);
        let shown: Vec<&str> = order
            .into_iter()
            .filter(|k| *k == nexus || !choices.hidden.iter().any(|h| h == k))
            .collect();
        // Another system's older kernels go where it goes.
        let parent = |u: &Unit| u.key.replacen("-advanced-", "-simple-", 1);

        let mut entries: Vec<String> = Vec::new();
        for key in &shown {
            for u in self.units() {
                let along = match u.role {
                    Role::Entry(_) => u.key == *key,
                    Role::Older => {
                        // Extra kernel words can stop NexusOS from starting;
                        // the older entries do not get them and stay.
                        *key == nexus && (choices.older || !choices.words.is_empty())
                    }
                    Role::Undo => *key == nexus,
                    Role::Advanced => parent(u) == *key,
                };
                if !along {
                    continue;
                }
                let is_nexus = u.key == nexus;
                let lines = dress(u, choices, is_nexus.then_some(&choices.words));
                let safe = (is_nexus && choices.safe).then(|| safe_graphics(&lines));
                // Under the script's own markers: the menu is read again, and
                // an entry is known by who wrote it.
                for lines in std::iter::once(lines).chain(safe) {
                    entries.push(format!("{BEGIN}{} ###", u.section));
                    entries.extend(lines);
                    entries.push(format!("{END}{} ###", u.section));
                }
            }
        }

        let mut out = String::new();
        let mut placed = false;
        let mut skip = false;
        for chunk in &self.chunks {
            match chunk {
                Chunk::Unit(_) if !placed => {
                    placed = true;
                    for l in &entries {
                        out.push_str(l);
                        out.push('\n');
                    }
                }
                Chunk::Unit(_) => {}
                Chunk::Text(l) => {
                    // The plain look is GRUB's own: without our theme.
                    if choices.look == Look::Plain && l.starts_with(BEGIN) && l.contains("99_nexus")
                    {
                        skip = true;
                    }
                    if !skip {
                        out.push_str(l);
                        out.push('\n');
                    }
                    if skip && l.starts_with(END) {
                        skip = false;
                    }
                }
            }
        }
        out.push_str(&tail(choices, &shown, &nexus));
        Ok(out)
    }
}

/// The entries in the chosen order: those not named keep theirs, and the
/// firmware's settings stay last among them.
pub fn arrange<'a>(order: &[String], listed: &[(&'a str, Kind)]) -> Vec<&'a str> {
    let mut out: Vec<&str> = Vec::new();
    for k in order {
        if let Some(e) = listed.iter().find(|e| e.0 == k)
            && !out.contains(&e.0)
        {
            out.push(e.0);
        }
    }
    let ordered = !out.is_empty();
    for &(key, kind) in listed {
        if out.contains(&key) {
            continue;
        }
        let firmware = out
            .iter()
            .position(|k| listed.iter().any(|l| l.0 == *k && l.1 == Kind::Firmware));
        match firmware.filter(|_| ordered && kind != Kind::Firmware) {
            Some(at) => out.insert(at, key),
            None => out.push(key),
        }
    }
    out
}

/// One unit as it goes into the menu.
fn dress(u: &Unit, choices: &Choices, words: Option<&String>) -> Vec<String> {
    let name = choices.names.get(&u.key);
    let mut lines = u.lines.clone();
    let mut first = true;
    for l in &mut lines {
        if keyword(l).is_none() {
            if let Some(words) = words.filter(|w| !w.is_empty())
                && l.split_whitespace().next() == Some("linux")
            {
                *l = format!("{} {words}", l.trim_end());
            }
            continue;
        }
        if std::mem::take(&mut first) {
            *l = retitle(l, name.map(String::as_str), &u.key);
        }
    }
    // "Start the one used last" needs every choice to be written down.
    if choices.default == super::LAST
        && matches!(u.role, Role::Entry(k) if k != Kind::Firmware)
        && let Some(at) = lines
            .iter()
            .position(|l| opens_brace(l.trim()) && keyword(l).is_some())
    {
        lines.insert(at + 1, "\tsavedefault".into());
    }
    lines
}

/// The entry's first line with `name` for a title, and with `key` for an id
/// where it had none, so that it can be named as the default.
fn retitle(line: &str, name: Option<&str>, key: &str) -> String {
    let indent = &line[..line.len() - line.trim_start().len()];
    let Some(rest) = keyword(line) else {
        return line.into();
    };
    let word_at = &line.trim_start()[..line.trim_start().len() - rest.len()];
    let rest = rest.trim_start();
    let Some((_, after)) = word(rest) else {
        return line.into();
    };
    let title = match name {
        Some(name) => format!("'{name}'"),
        None => rest[..rest.len() - after.len()].to_owned(),
    };
    let id = if id_of(line).is_none() {
        format!(" --id '{key}'")
    } else {
        String::new()
    };
    format!("{indent}{word_at} {title}{id}{after}")
}

/// NexusOS with the simplest graphics, for a screen that stays black.
fn safe_graphics(nexus: &[String]) -> Vec<String> {
    let mut lines = nexus.to_vec();
    let mut first = true;
    for l in &mut lines {
        if keyword(l).is_some() {
            if std::mem::take(&mut first) {
                let title = "NexusOS (safe graphics)";
                let brace = if l.contains("--class") {
                    " --class nexusos"
                } else {
                    ""
                };
                *l = format!("menuentry '{title}'{brace} --id '{SAFE_KEY}' {{");
            }
        } else if l.split_whitespace().next() == Some("linux") {
            *l = format!("{} nomodeset", l.trim_end());
        }
    }
    lines
}

/// The settings, after everything else in the menu: the last word counts.
fn tail(choices: &Choices, shown: &[&str], nexus: &str) -> String {
    let mut out = String::from("\n### NexusOS boot choices ###\n");
    let default = shown
        .iter()
        .find(|k| **k == choices.default)
        .copied()
        .unwrap_or(nexus);
    // A one-time choice (next_entry) stays in charge.
    out.push_str("if [ \"${boot_once}\" != true ]; then\n");
    if choices.default == super::LAST {
        out.push_str(&format!(
            "  if [ -n \"${{saved_entry}}\" ]; then\n    set default=\"${{saved_entry}}\"\n  else\n    set default='{nexus}'\n  fi\n"
        ));
    } else {
        out.push_str(&format!("  set default='{default}'\n"));
    }
    out.push_str("fi\n");
    match choices.timeout {
        0 => out.push_str("set timeout_style=hidden\nset timeout=1\n"),
        t => out.push_str(&format!("set timeout_style=menu\nset timeout={t}\n")),
    }
    // After a new version that did not start twice (99_zz_nexus_restore).
    out.push_str(
        "if [ -n \"${nexus_go_back}\" ]; then\n  set default=\"${nexus_go_back}\"\n  set timeout_style=menu\n  set timeout=-1\nfi\n",
    );
    // Restarting into a system must not wait for a key.
    out.push_str("if [ \"${boot_once}\" = true ]; then\n  set timeout=1\nfi\n");
    if choices.timeout == 0 {
        out.push_str(
            "insmod keystatus\nif keystatus --shift; then\n  set timeout_style=menu\n  set timeout=-1\nfi\n",
        );
    }
    if choices.look == Look::Accent && choices.large {
        out.push_str(
            "if [ -s $prefix/themes/nexus/menu-large.txt -a -s $prefix/themes/nexus/large.pf2 ]; then\n  loadfont $prefix/themes/nexus/large.pf2\n  set theme=$prefix/themes/nexus/menu-large.txt\n  export theme\nfi\n",
        );
    }
    out
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// As `grub-mkconfig` of an installed NexusOS 0.1.0 wrote it, shortened,
    /// with a Windows and another Linux beside it.
    pub const MENU: &str = include_str!("testdata/grub.cfg");
    pub const NEXUS: &str = "gnulinux-simple-6f5ffe07-0d3c-4838-b7f6-175716f52e5c";
    pub const WINDOWS: &str = "osprober-efi-4C1B-A5EC";
    pub const DEBIAN: &str = "osprober-gnulinux-simple-11111111-2222-3333-4444-555555555555";
    pub const CHAIN: &str = "chain-ABCD-0001";

    fn menu() -> Menu {
        Menu::parse(MENU).unwrap()
    }

    fn keys(m: &Menu) -> Vec<String> {
        m.entries().into_iter().map(|e| e.key).collect()
    }

    fn files(name: &str) -> bool {
        name == "vmlinuz-7.3.8+deb13-amd64"
            || name == "initrd.img-7.3.8+deb13-amd64"
            || name == "nexus-splash.img"
    }

    fn choices() -> Choices {
        Choices {
            timeout: 5,
            older: true,
            ..Choices::default()
        }
    }

    #[test]
    fn words_are_read_like_a_shell() {
        assert_eq!(word(" 'a b' c").unwrap().0, "a b");
        assert_eq!(word(r"'it'\''s' x").unwrap().0, "it's");
        assert_eq!(
            word("\"Undo the last update\" {").unwrap().0,
            "Undo the last update"
        );
        assert!(word("'open").is_none());
    }

    #[test]
    fn entries_are_found_with_stable_keys() {
        let e = menu().entries();
        let got: Vec<(&str, Kind)> = e.iter().map(|e| (e.key.as_str(), e.kind)).collect();
        assert_eq!(
            got,
            [
                (NEXUS, Kind::Nexus),
                (WINDOWS, Kind::Windows),
                (DEBIAN, Kind::Linux),
                (CHAIN, Kind::Linux),
                ("uefi-firmware", Kind::Firmware),
            ]
        );
        assert_eq!(e[1].title, "Windows Boot Manager (on /dev/vda1)");
        // A new kernel changes titles of older entries, never these keys.
        let newer = MENU.replace("7.3.8", "7.4.1");
        assert_eq!(keys(&Menu::parse(&newer).unwrap()), keys(&menu()));
    }

    #[test]
    fn going_back_follows_nexusos_and_keeps_its_names() {
        let entry = |n: u8| {
            format!("menuentry 'Go back to NexusOS 0.1.{n} (29 December)' --class nexus --id nexus-restore-{n} {{\n  linux /boot/nexus-restore/{n}/boot/vmlinuz-1 nexus.restore={n}\n}}\n")
        };
        let text = format!(
            "{MENU}\n{BEGIN}12_nexus_restore ###\n{}{}{END}12_nexus_restore ###\n",
            entry(1),
            entry(2)
        );
        let menu = Menu::parse(&text).unwrap();
        assert!(!menu.entries().iter().any(|e| e.title.starts_with("Go back")));
        let mut c = choices();
        c.order = vec![WINDOWS.into(), NEXUS.into()];
        let out = menu.render(&c).unwrap();
        let at = |s: &str| out.find(s).unwrap_or_else(|| panic!("{s} is missing"));
        assert!(at("--id nexus-restore-1 ") > at("'NexusOS GNU/Linux'"));
        assert!(at("--id nexus-restore-2 ") > at("--id nexus-restore-1 "));
        // The preselection of a bad start has the last word over the choices.
        assert!(at("set default=\"${nexus_go_back}\"") > at(&format!("set default='{NEXUS}'")));
        Menu::parse(&out).unwrap();
    }

    #[test]
    fn a_menu_that_does_not_close_is_refused() {
        assert!(Menu::parse("menuentry 'a' {\n").is_err());
        assert!(Menu::parse("}\n").is_err());
        assert!(Menu::parse("fi\n").is_err());
        assert!(Menu::parse("").unwrap().render(&choices()).is_err());
    }

    #[test]
    fn order_names_and_hiding_are_applied() {
        let mut c = choices();
        c.order = vec![WINDOWS.into(), NEXUS.into(), "uefi-firmware".into()];
        c.hidden = vec![DEBIAN.into(), NEXUS.into()];
        c.names.insert(WINDOWS.into(), "Windows 11".into());
        c.default = WINDOWS.into();
        let out = menu().render(&c).unwrap();
        let again = Menu::parse(&out).unwrap();
        // NexusOS cannot be hidden. The chain entry, not named, sits before
        // the firmware's settings.
        assert_eq!(keys(&again), [WINDOWS, NEXUS, CHAIN, "uefi-firmware"]);
        assert_eq!(again.entries()[0].title, "Windows 11");
        assert!(!out.contains("Debian"), "hidden with its older kernels");
        assert!(out.contains(&format!("set default='{WINDOWS}'")));
        assert!(out.contains("set timeout_style=menu\nset timeout=5"));
        // Undo and older kernels follow NexusOS; the undo stays conditional.
        let at = |s: &str| out.find(s).unwrap_or_else(|| panic!("{s} is missing"));
        assert!(at("Advanced options for NexusOS") > at("'NexusOS GNU/Linux'"));
        assert!(at("if [ -f /boot/nexus-undo-available ]") > at("Advanced options for NexusOS"));
        // The theme and the functions the entries call are still there.
        assert!(out.contains("themes/nexus/menu.txt") && out.contains("function gfxmode"));
        again.check(files).unwrap();
        // Applied again on what it made, nothing changes.
        assert_eq!(
            keys(&Menu::parse(&again.render(&c).unwrap()).unwrap()),
            keys(&again)
        );
    }

    #[test]
    fn the_default_is_nexus_unless_it_is_shown_and_chosen() {
        let mut c = choices();
        c.order = vec![WINDOWS.into(), NEXUS.into()];
        for default in ["", "gone-entry", DEBIAN] {
            c.default = default.into();
            c.hidden = vec![DEBIAN.into()];
            let out = menu().render(&c).unwrap();
            assert!(out.contains(&format!("set default='{NEXUS}'")), "{default}");
        }
    }

    #[test]
    fn the_one_used_last_is_remembered() {
        let mut c = choices();
        c.default = super::super::LAST.into();
        let out = menu().render(&c).unwrap();
        assert!(out.contains("set default=\"${saved_entry}\""));
        // NexusOS, its safe copy aside: Windows, Debian and the chain entry.
        assert_eq!(out.matches("\tsavedefault\n").count(), 4);
    }

    #[test]
    fn time_look_words_and_safe_graphics() {
        let mut c = choices();
        c.timeout = 0;
        let out = menu().render(&c).unwrap();
        assert!(out.contains("set timeout_style=hidden\nset timeout=1"));
        assert!(out.ends_with("set timeout=-1\nfi\n"));
        c.timeout = -1;
        assert!(menu().render(&c).unwrap().contains("set timeout=-1"));
        c.look = Look::Plain;
        c.words = "amdgpu.dc=0 pcie_aspm=off".into();
        c.safe = true;
        c.older = false;
        let out = menu().render(&c).unwrap();
        assert!(!out.contains("themes/nexus"));
        // Words go to the plain NexusOS entry and its safe copy only, and the
        // older kernels stay as the way back.
        assert_eq!(out.matches("pcie_aspm=off").count(), 2);
        assert!(out.contains("nomodeset") && out.contains(SAFE_KEY));
        assert!(out.contains("Advanced options for NexusOS"));
        c.words.clear();
        assert!(
            !menu()
                .render(&c)
                .unwrap()
                .contains("Advanced options for NexusOS")
        );
        let again = Menu::parse(&out).unwrap();
        again.check(files).unwrap();
        assert!(!keys(&again).contains(&SAFE_KEY.to_owned()));
    }

    #[test]
    fn a_menu_without_a_startable_nexus_is_refused() {
        assert!(menu().check(|_| false).is_err());
        assert!(menu().check(|n| n != "nexus-splash.img").is_err());
        let none = Menu::parse(&MENU.replace("gnulinux-simple-", "other-")).unwrap();
        assert!(none.check(files).is_err());
    }

    #[test]
    fn whatever_is_chosen_nexus_stays() {
        let mut seed = 0x2545_f491_4f6c_dd1du64;
        let mut next = move |n: usize| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed % n as u64) as usize
        };
        let pool = [
            NEXUS,
            WINDOWS,
            DEBIAN,
            CHAIN,
            "uefi-firmware",
            "nonsense",
            "undo",
        ];
        for round in 0..2000 {
            let some = |next: &mut dyn FnMut(usize) -> usize| -> Vec<String> {
                (0..next(8))
                    .map(|_| pool[next(pool.len())].to_owned())
                    .collect()
            };
            let mut c = choices();
            c.order = some(&mut next);
            c.hidden = some(&mut next);
            c.default = pool[next(pool.len())].into();
            c.timeout = next(62) as i32 - 1;
            c.older = next(2) == 0;
            c.safe = next(2) == 0;
            c.look = if next(2) == 0 {
                Look::Plain
            } else {
                Look::Accent
            };
            let out = menu().render(&c).unwrap();
            let again = Menu::parse(&out).unwrap_or_else(|e| panic!("{round}: {e}"));
            again
                .check(files)
                .unwrap_or_else(|e| panic!("{round}: {e}"));
            let k = keys(&again);
            let mut unique = k.clone();
            unique.sort();
            unique.dedup();
            assert_eq!(unique.len(), k.len(), "{round}: twice");
        }
    }
}
