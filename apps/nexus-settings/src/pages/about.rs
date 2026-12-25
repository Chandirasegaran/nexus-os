use super::{Fx, Msg, State as Shared, Then, system};
use crate::{
    rows::{Group, Row, Value, group},
    sheet::{Field, Form, Sheet},
};
use zbus::blocking::Proxy;

#[derive(Debug, Clone, Default)]
pub struct About {
    pub name: String,
    /// `hostnamed` answered, so the name can be changed.
    pub rename: bool,
    pub facts: Vec<(&'static str, &'static str, String)>,
}

fn file(path: &str) -> String {
    std::fs::read_to_string(path)
        .unwrap_or_default()
        .trim()
        .to_owned()
}

fn field(text: &str, key: &str, sep: char) -> Option<String> {
    text.lines()
        .filter_map(|l| l.split_once(sep))
        .find(|(k, _)| k.trim() == key)
        .map(|(_, v)| v.trim().trim_matches('"').to_owned())
}

fn gib(bytes: u64) -> String {
    format!("{:.1} GB", bytes as f64 / f64::from(1 << 30))
}

fn processor() -> String {
    let cpu = file("/proc/cpuinfo");
    let threads = cpu.lines().filter(|l| l.starts_with("processor")).count();
    let name = field(&cpu, "model name", ':').unwrap_or_else(|| std::env::consts::ARCH.into());
    format!("{name}, {threads} threads")
}

fn graphics() -> String {
    let listed = system::run("lspci", &["-mm"]).unwrap_or_default();
    let names: Vec<String> = listed
        .lines()
        .filter(|l| l.contains("VGA") || l.contains("3D controller") || l.contains("Display"))
        .filter_map(|l| {
            // slot "class" "vendor" "device" ...
            let q: Vec<&str> = l.split('"').collect();
            Some(format!("{} {}", q.get(3)?, q.get(5)?))
        })
        .collect();
    names.join(", ")
}

fn disk() -> Option<String> {
    let s = rustix::fs::statvfs("/").ok()?;
    let total = s.f_blocks * s.f_frsize;
    let free = s.f_bavail * s.f_frsize;
    Some(format!("{} free of {}", gib(free), gib(total)))
}

fn read() -> About {
    let release = file("/etc/os-release");
    let memory = field(&file("/proc/meminfo"), "MemTotal", ':')
        .and_then(|v| v.split_whitespace().next()?.parse::<u64>().ok())
        .map(|kb| gib(kb * 1024));
    let model = format!(
        "{} {}",
        file("/sys/class/dmi/id/sys_vendor"),
        file("/sys/class/dmi/id/product_version")
    );
    let mut facts = vec![(
        "version",
        "Version",
        field(&release, "PRETTY_NAME", '=').unwrap_or_default(),
    )];
    facts.push(("kernel", "Kernel", file("/proc/sys/kernel/osrelease")));
    facts.push(("model", "Model", model.trim().to_owned()));
    facts.push(("hardware", "Processor", processor()));
    facts.push(("memory", "Memory", memory.unwrap_or_default()));
    facts.push(("graphics", "Graphics", graphics()));
    facts.push(("disk", "System disk", disk().unwrap_or_default()));
    facts.retain(|f| !f.2.is_empty());
    let host = system::bus().ok().and_then(|c| {
        let p = Proxy::new(
            &c,
            "org.freedesktop.hostname1",
            "/org/freedesktop/hostname1",
            "org.freedesktop.hostname1",
        )
        .ok()?;
        p.get_property::<String>("Hostname").ok()
    });
    About {
        rename: host.is_some(),
        name: host.unwrap_or_else(|| file("/proc/sys/kernel/hostname")),
        facts,
    }
}

/// This computer in three lines, for the home page: its name, its model and
/// the system on it.
pub fn identity() -> [String; 3] {
    let release = file("/etc/os-release");
    let dmi = |f: &str| file(&format!("/sys/class/dmi/id/{f}"));
    // Lenovo and others keep the name people know in the version.
    let version = dmi("product_version");
    let product = if version.contains(' ') {
        version
    } else {
        dmi("product_name")
    };
    [
        file("/proc/sys/kernel/hostname"),
        format!("{} {product}", dmi("sys_vendor")).trim().to_owned(),
        field(&release, "PRETTY_NAME", '=').unwrap_or_default(),
    ]
}

pub fn enter(fx: &mut Fx) {
    fx.task(system::later(|| Msg::About(Box::new(read()), None)));
}

fn words(a: &About) -> String {
    let mut out = format!("Computer name: {}\n", a.name);
    for (_, name, value) in &a.facts {
        out.push_str(&format!("{name}: {value}\n"));
    }
    out
}

pub fn groups(s: &Shared) -> Vec<Group> {
    let Some(a) = &s.about else {
        return Vec::new();
    };
    let mut name = Row::info("computer-name", "Computer name", a.name.clone());
    if a.rename {
        name = Row::new(
            "computer-name",
            "Computer name",
            crate::rows::Control::Open(a.name.clone()),
        );
    }
    let mut facts = vec![name];
    facts.extend(
        a.facts
            .iter()
            .map(|(id, name, value)| Row::info(*id, *name, value.clone())),
    );
    let more = vec![
        Row::info("test-update", "Test update", "0.1.1.1 is here")
            .help("Only for trying updates. Undo the last update takes this row away."),
        Row::button("licences", "Licences", "Show")
            .help("NexusOS is open source; so is what it is made of."),
        Row::button("copy-info", "Copy for support", "Copy").help("The details above, as text."),
    ];
    let made = Row::new(
        "developer",
        "Developer",
        crate::rows::Control::Open("Chandirasegaran".to_owned()),
    );
    vec![
        group("This computer", facts),
        group("", more),
        group("", vec![made, super::developer::website()]),
    ]
}

pub fn act(s: &mut Shared, id: &str, value: Value, fx: &mut Fx) {
    if id == "website" {
        return super::developer::act(s, id, value, fx);
    }
    let Some(a) = &s.about else {
        return;
    };
    match (id, value) {
        ("computer-name", Value::Press(_)) => {
            fx.sheet = Some(Sheet::Form(
                Form::new(
                    "Rename this computer",
                    "Letters, digits and hyphens.",
                    "Rename",
                    Then::Rename,
                )
                .field(Field::new("Name", a.name.clone())),
            ));
        }
        ("copy-info", _) => {
            fx.task(iced::clipboard::write(words(a)));
            fx.say("Copied");
        }
        ("licences", _) => {
            let folder = "/usr/share/common-licenses";
            if std::process::Command::new("xdg-open")
                .arg(folder)
                .spawn()
                .is_err()
            {
                fx.say(format!("They are in {folder}"));
            }
        }
        _ => {}
    }
}

fn fits(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 63
        && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
        && !name.starts_with('-')
        && !name.ends_with('-')
}

pub fn rename(values: &[String], fx: &mut Fx) -> Result<(), String> {
    let name = values.first().map_or("", |v| v.trim()).to_owned();
    if !fits(&name) {
        return Err("Use letters, digits and hyphens, at most 63.".into());
    }
    fx.task(system::later(move || {
        let done = system::bus().and_then(|c| {
            Proxy::new(
                &c,
                "org.freedesktop.hostname1",
                "/org/freedesktop/hostname1",
                "org.freedesktop.hostname1",
            )?
            .call::<_, _, ()>("SetStaticHostname", &(name.as_str(), true))
        });
        Msg::About(Box::new(read()), done.err().map(|e| system::why(&e)))
    }));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_of_computers() {
        assert!(fits("yoga-7"));
        assert!(!fits("") && !fits("a b") && !fits("-a") && !fits(&"x".repeat(64)));
        assert_eq!(
            field("PRETTY_NAME=\"N 1\"\n", "PRETTY_NAME", '='),
            Some("N 1".into())
        );
    }
}
