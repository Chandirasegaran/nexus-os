//! Printers and scanners. Everything a printer says about itself has been
//! cleaned by `nexus-print`.

use super::{Fx, Msg, State as Shared, Then, system};
use crate::{
    rows::{Control, Group, Row, Value, group},
    sheet::{Field, Form, Sheet},
};
use nexus_print::{Cups, Device, Job, Printer, address_uri, queue_name, words};

/// What CUPS said last.
#[derive(Debug, Clone, Default)]
pub struct Data {
    /// CUPS answered.
    pub running: bool,
    pub list: Vec<Printer>,
    /// The printer whose jobs these are, and those still waiting.
    pub of: String,
    pub jobs: Vec<Job>,
}

#[derive(Default)]
pub struct State {
    pub data: Option<Data>,
    selected: Option<String>,
    /// Found on the network or USB, once looked for.
    found: Option<Vec<Device>>,
    searching: bool,
    scanners: Option<Vec<String>>,
    scanning: bool,
    /// A look at the waiting jobs is on its way.
    watching: bool,
}

impl State {
    /// The printer shown below the list: the one chosen, else the default.
    fn shown(&self) -> Option<&Printer> {
        let list = &self.data.as_ref()?.list;
        self.selected
            .as_ref()
            .and_then(|s| list.iter().find(|p| &p.name == s))
            .or_else(|| list.iter().find(|p| p.default))
            .or_else(|| list.first())
    }
}

fn read(selected: Option<String>) -> Data {
    let cups = Cups::new();
    let Ok(list) = cups.printers() else {
        return Data::default();
    };
    let of = selected
        .filter(|s| list.iter().any(|p| &p.name == s))
        .or_else(|| list.iter().find(|p| p.default).map(|p| p.name.clone()))
        .or_else(|| list.first().map(|p| p.name.clone()))
        .unwrap_or_default();
    let jobs = if of.is_empty() {
        Vec::new()
    } else {
        cups.jobs(&of).unwrap_or_default()
    };
    Data {
        running: true,
        list,
        of,
        jobs,
    }
}

fn message(data: Data, said: Option<String>) -> Msg {
    Msg::Printers(Box::new(data), said)
}

fn refresh(s: &Shared, fx: &mut Fx) {
    let selected = s.printers.selected.clone();
    fx.task(system::later(move || message(read(selected), None)));
}

/// Ask something of CUPS elsewhere, then read everything again.
fn ask(
    s: &Shared,
    fx: &mut Fx,
    done: &'static str,
    work: impl FnOnce(&Cups) -> nexus_print::Result<()> + Send + 'static,
) {
    let selected = s.printers.selected.clone();
    fx.task(system::later(move || {
        let said = match work(&Cups::new()) {
            Ok(()) => done.to_owned(),
            Err(e) => e.to_string(),
        };
        message(read(selected), Some(said))
    }));
}

pub fn enter(s: &mut Shared, fx: &mut Fx) {
    refresh(s, fx);
}

pub fn update(s: &mut Shared, data: Data, fx: &mut Fx) {
    s.printers.watching = false;
    let waiting = !data.jobs.is_empty();
    s.printers.data = Some(data);
    // Only while something is waiting and the page shows.
    if waiting && s.in_view == "printers" {
        s.printers.watching = true;
        let selected = s.printers.selected.clone();
        fx.task(system::later(move || {
            std::thread::sleep(std::time::Duration::from_secs(3));
            message(read(selected), None)
        }));
    }
}

pub fn found(s: &mut Shared, result: Result<Vec<Device>, String>, fx: &mut Fx) {
    s.printers.searching = false;
    match result {
        Ok(mut list) => {
            // Not the ones already added.
            if let Some(data) = &s.printers.data {
                list.retain(|d| {
                    let name = queue_name(&d.name);
                    data.list.iter().all(|p| p.name != name)
                });
            }
            s.printers.found = Some(list);
        }
        Err(e) => fx.say(e),
    }
}

pub fn scanners(s: &mut Shared, list: Vec<String>) {
    s.printers.scanning = false;
    s.printers.scanners = Some(list);
}

/// The names `scanimage` gives, cleaned.
fn look_for_scanners() -> Vec<String> {
    system::run("scanimage", &["-f", "%v %m%n"])
        .unwrap_or_default()
        .lines()
        .map(|l| nexus_print::ipp::clean(l.trim().as_bytes()))
        .filter(|l| !l.is_empty())
        .take(16)
        .collect()
}

/// A queue name not yet taken.
fn free_name(s: &Shared, wanted: &str) -> String {
    let taken = |n: &str| {
        s.printers
            .data
            .as_ref()
            .is_some_and(|d| d.list.iter().any(|p| p.name.eq_ignore_ascii_case(n)))
    };
    let base = queue_name(wanted);
    let mut name = base.clone();
    let mut i = 2;
    while taken(&name) {
        name = format!("{base}_{i}");
        i += 1;
    }
    name
}

fn add(s: &mut Shared, fx: &mut Fx, device: Device) {
    let name = free_name(s, &device.name);
    s.printers.selected = Some(name.clone());
    s.printers.found = None;
    fx.say("Adding the printer\u{2026}");
    ask(s, fx, "Printer added", move |c| {
        c.add(&name, &device.uri, &device.name, &device.id)?;
        // The first printer is the one to use.
        if c.default_name()?.is_none() {
            c.set_default(&name)?;
        }
        Ok(())
    });
}

fn label(p: &Printer) -> String {
    if p.info.is_empty() {
        p.name.replace('_', " ")
    } else {
        p.info.clone()
    }
}

/// The paper sizes of a printer, one for each name.
fn papers(p: &Printer) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = Vec::new();
    for media in &p.media {
        let name = words::paper(media);
        if out.iter().all(|o| o.0 != name) {
            out.push((name, media.clone()));
        }
    }
    out
}

const SIDES: [(&str, &str); 3] = [
    ("one-sided", "One side"),
    ("two-sided-long-edge", "Both sides"),
    ("two-sided-short-edge", "Both, flip short edge"),
];

fn sides(p: &Printer) -> Vec<(&'static str, &'static str)> {
    SIDES
        .into_iter()
        .filter(|s| p.sides.iter().any(|x| x == s.0))
        .collect()
}

fn one(p: &Printer, data: &Data) -> Vec<Group> {
    let mut rows = vec![Row::info("printer-state", "State", words::state(p))];
    let said = p.markers.iter().any(|m| m.level.is_some());
    for (i, m) in p.markers.iter().enumerate().take(8) {
        let Some(level) = m.level else { continue };
        let name = if m.name.is_empty() {
            "Ink or toner"
        } else {
            &m.name
        };
        rows.push(
            Row::new(format!("ink:{i}"), name, Control::Meter(level.into()))
                .help(format!("{level} % left")),
        );
    }
    if !said {
        rows.push(Row::info("ink", "Ink or toner", "The printer does not say"));
    }
    let papers = papers(p);
    if papers.len() > 1 {
        let at = papers
            .iter()
            .position(|x| x.0 == words::paper(&p.media_default));
        rows.push(Row::list(
            "printer-paper",
            "Paper size",
            papers.into_iter().map(|x| x.0).collect(),
            at,
        ));
    }
    let sides = sides(p);
    if sides.len() > 1 {
        rows.push(Row::list(
            "printer-sides",
            "Print on",
            sides.iter().map(|x| x.1.to_owned()).collect(),
            sides.iter().position(|x| x.0 == p.sides_default),
        ));
    }
    if !p.default {
        rows.push(Row::button(
            "printer-default",
            "Default printer",
            "Use this one",
        ));
    }
    rows.push(Row::new(
        "printer-do",
        "Queue",
        Control::Buttons(vec![
            "Test page".into(),
            if p.state == 5 { "Resume" } else { "Pause" }.into(),
        ]),
    ));
    rows.push(Row::button(
        "printer-remove",
        "Remove this printer",
        "Remove",
    ));
    let mut out = vec![group(label(p), rows)];
    if data.of == p.name && !data.jobs.is_empty() {
        let jobs = data
            .jobs
            .iter()
            .take(20)
            .map(|j| {
                let name = if j.name.is_empty() {
                    "A document"
                } else {
                    &j.name
                };
                let state = match j.state {
                    5 => "Printing",
                    4 => "Held",
                    6 => "Stopped",
                    _ => "Waiting",
                };
                Row::button(format!("job:{}", j.id), name, "Cancel").help(state)
            })
            .collect();
        out.push(group("Waiting", jobs));
    }
    out
}

pub fn groups(s: &Shared) -> Vec<Group> {
    let Some(data) = &s.printers.data else {
        return Vec::new();
    };
    if !data.running {
        return vec![group(
            "Printers",
            vec![Row::info("printers-off", "Printing", "Not available")],
        )];
    }
    let shown = s.printers.shown().map(|p| p.name.clone());
    let mut list: Vec<Row> = data
        .list
        .iter()
        .map(|p| {
            let mut help = words::state(p);
            if p.default {
                help.push_str(", used by default");
            }
            let open = if shown.as_ref() == Some(&p.name) {
                "Shown below"
            } else {
                "Show"
            };
            Row::new(
                format!("printer:{}", p.name),
                label(p),
                Control::Open(open.into()),
            )
            .help(help)
        })
        .collect();
    if list.is_empty() {
        list.push(Row::info(
            "printers-none",
            "No printer yet",
            "Add one below",
        ));
    }
    let mut out = vec![group("Printers", list)];
    if let Some(p) = s.printers.shown() {
        out.extend(one(p, data));
    }

    let mut new = vec![
        Row::new(
            "printer-add",
            "Add a printer",
            Control::Buttons(vec!["Find".into(), "By address".into()]),
        )
        .help(if s.printers.searching {
            "Looking for printers\u{2026}"
        } else {
            "Printers on the network or on USB."
        }),
    ];
    if let Some(found) = &s.printers.found {
        for (i, d) in found.iter().enumerate().take(20) {
            let by = if d.uri.starts_with("usb:") {
                "On USB"
            } else {
                "On the network"
            };
            new.push(Row::button(format!("found:{i}"), d.name.clone(), "Add").help(by));
        }
        if found.is_empty() {
            new.push(Row::info(
                "found-none",
                "Nothing new found",
                "Try the address",
            ));
        }
    }
    out.push(group("New", new));

    let mut scan =
        vec![
            Row::button("scanners", "Scanners", "Look for them").help(if s.printers.scanning {
                "Looking for scanners\u{2026}"
            } else {
                "Network and USB scanners work in scanning programs."
            }),
        ];
    if let Some(found) = &s.printers.scanners {
        for (i, name) in found.iter().enumerate() {
            scan.push(Row::info(format!("scanner:{i}"), name.clone(), "Ready"));
        }
        if found.is_empty() {
            scan.push(Row::info("scanner-none", "No scanner found", ""));
        }
    }
    out.push(group("Scanners", scan));
    out
}

pub fn act(s: &mut Shared, id: &str, value: Value, fx: &mut Fx) {
    if let Some(name) = id.strip_prefix("printer:") {
        s.printers.selected = Some(name.to_owned());
        refresh(s, fx);
        return;
    }
    if let Some(i) = id
        .strip_prefix("found:")
        .and_then(|i| i.parse::<usize>().ok())
    {
        let device = s.printers.found.as_ref().and_then(|f| f.get(i)).cloned();
        if let Some(d) = device {
            add(s, fx, d);
        }
        return;
    }
    match (id, &value) {
        ("printer-add", Value::Press(0)) if !s.printers.searching => {
            s.printers.searching = true;
            fx.task(system::later(|| {
                Msg::PrintersFound(Cups::new().devices().map_err(|e| e.to_string()))
            }));
            return;
        }
        ("printer-add", Value::Press(1)) => {
            let form = Form::new(
                "Add a printer",
                "Its name on the network or its number, such as 192.168.1.20.",
                "Add",
                Then::PrinterAddress,
            )
            .field(Field::new("Address", ""));
            fx.sheet = Some(Sheet::Form(form));
            return;
        }
        ("scanners", _) if !s.printers.scanning => {
            s.printers.scanning = true;
            fx.task(system::later(|| Msg::Scanners(look_for_scanners())));
            return;
        }
        _ => {}
    }
    let Some(p) = s.printers.shown().cloned() else {
        return;
    };
    let name = p.name.clone();
    if let Some(job) = id.strip_prefix("job:").and_then(|i| i.parse::<i32>().ok()) {
        ask(s, fx, "Cancelled", move |c| c.cancel(&name, job));
        return;
    }
    match (id, value) {
        ("printer-default", _) => ask(s, fx, "Now the default", move |c| c.set_default(&name)),
        ("printer-do", Value::Press(0)) => {
            ask(s, fx, "Test page sent", move |c| {
                c.test_page(&name).map(drop)
            });
        }
        ("printer-do", Value::Press(1)) => {
            if p.state == 5 {
                ask(s, fx, "Printing again", move |c| c.resume(&name));
            } else {
                ask(s, fx, "Paused", move |c| c.pause(&name));
            }
        }
        ("printer-remove", _) => {
            fx.sheet = Some(Sheet::Form(Form::new(
                format!("Remove {}?", label(&p)),
                "Jobs waiting for it are thrown away.",
                "Remove",
                Then::PrinterRemove(name),
            )));
        }
        ("printer-paper", Value::Pick(i)) => {
            if let Some((_, media)) = papers(&p).into_iter().nth(i) {
                ask(s, fx, "Saved", move |c| {
                    c.set_option(&name, "media", &media)
                });
            }
        }
        ("printer-sides", Value::Pick(i)) => {
            if let Some((key, _)) = sides(&p).into_iter().nth(i) {
                ask(s, fx, "Saved", move |c| c.set_option(&name, "sides", key));
            }
        }
        _ => {}
    }
}

pub fn submit(s: &mut Shared, then: &Then, values: &[String], fx: &mut Fx) -> Result<(), String> {
    match then {
        Then::PrinterRemove(name) => {
            let name = name.clone();
            s.printers.selected = None;
            ask(s, fx, "Printer removed", move |c| c.remove(&name));
        }
        Then::PrinterAddress => {
            let typed = values.first().map_or("", String::as_str);
            let uri = address_uri(typed).ok_or("That is not a printer's address.")?;
            let host = uri
                .split_once("://")
                .and_then(|(_, rest)| rest.split('/').next())
                .unwrap_or("Printer")
                .to_owned();
            add(
                s,
                fx,
                Device {
                    name: host,
                    uri,
                    id: String::new(),
                },
            );
        }
        _ => {}
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paper_names_once_and_only_known_sides() {
        let p = Printer {
            media: vec![
                "iso_a4_210x297mm".into(),
                "iso_a4_210x297mm".into(),
                "na_letter_8.5x11in".into(),
            ],
            sides: vec!["one-sided".into(), "odd".into()],
            ..Printer::default()
        };
        assert_eq!(papers(&p).len(), 2);
        assert_eq!(sides(&p).len(), 1);
    }
}
