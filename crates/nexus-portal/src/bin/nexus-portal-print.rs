//! The print window: which printer, how many, which pages. The request comes
//! as JSON on standard input; the answer is one line on standard output, and
//! no line means "no".

use iced::{
    Alignment, Element, Length, Size, Task,
    keyboard::{Key, key::Named},
    widget::{Space, column, container, operation, row, text, text_input},
};
use nexus_app::{App, Cx, Info, Item, KeyPress};
use nexus_portal::printing::{MAX_IPC_BYTES, PrintAnswer, PrintRequest};
use nexus_print::{Cups, Printer, words};
use nexus_ui::{Kind, Ui, nav::Ring};
use std::{
    io::{Read, Write},
    process::ExitCode,
    sync::OnceLock,
};

/// The field for page numbers.
const PAGES_ID: &str = "print-pages";

static REQUEST: OnceLock<PrintRequest> = OnceLock::new();

/// Sizes offered for a PDF, or when a printer names none.
const PAPERS: [&str; 5] = [
    "iso_a4_210x297mm",
    "na_letter_8.5x11in",
    "iso_a5_148x210mm",
    "na_legal_8.5x14in",
    "iso_a3_297x420mm",
];

const SIDES: [(&str, &str); 3] = [
    ("one-sided", "One side"),
    ("two-sided-long-edge", "Both sides"),
    ("two-sided-short-edge", "Both, flip short edge"),
];

#[derive(Debug, Clone)]
enum Msg {
    Printers(Result<Vec<Printer>, String>),
    ChoosePrinter,
    Printer(Option<String>),
    ChoosePaper,
    Paper(String),
    ChooseSides,
    Sides(String),
    Fewer,
    More,
    AllPages(bool),
    Pages(String),
    Color(bool),
    Confirm,
    Cancel,
    Key(KeyPress),
}

struct Print {
    request: PrintRequest,
    /// `None` while CUPS is asked.
    printers: Option<Vec<Printer>>,
    /// Why there are none.
    trouble: Option<String>,
    printer: Option<String>,
    copies: u32,
    all: bool,
    pages: String,
    paper: String,
    sides: String,
    color: bool,
    ring: Ring,
}

/// Run `work` elsewhere and take its answer as a message.
fn beside<T: Send + 'static>(work: impl FnOnce() -> T + Send + 'static) -> Task<T> {
    Task::future(blocking::unblock(work))
}

impl Print {
    fn now(&self) -> Option<&Printer> {
        let name = self.printer.as_ref()?;
        self.printers.as_ref()?.iter().find(|p| &p.name == name)
    }

    fn choose(&mut self, name: Option<String>) {
        self.printer = name;
        let (paper, sides, color) = match self.now() {
            Some(p) => (p.media_default.clone(), p.sides_default.clone(), p.color),
            None => (String::new(), String::new(), true),
        };
        let asked = self.request.paper.as_ref().and_then(|asked| {
            self.papers()
                .into_iter()
                .find(|m| words::paper(m) == words::paper(asked))
        });
        self.paper = asked.unwrap_or_else(|| {
            if paper.is_empty() {
                PAPERS[0].into()
            } else {
                paper
            }
        });
        self.sides = sides;
        self.color = color;
    }

    /// The paper sizes to offer, one for each name.
    fn papers(&self) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        let theirs = self.now().map(|p| p.media.clone()).unwrap_or_default();
        let list = if theirs.is_empty() {
            PAPERS.map(String::from).to_vec()
        } else {
            theirs
        };
        for media in list {
            if out.iter().all(|m| words::paper(m) != words::paper(&media)) {
                out.push(media);
            }
        }
        out
    }

    fn sides_offered(&self) -> Vec<(&'static str, &'static str)> {
        let Some(p) = self.now() else {
            return Vec::new();
        };
        let offered: Vec<_> = SIDES
            .into_iter()
            .filter(|s| p.sides.iter().any(|x| x == s.0))
            .collect();
        if offered.len() > 1 {
            offered
        } else {
            Vec::new()
        }
    }

    /// A paper size does something: not for a PDF that is drawn already.
    fn paper_matters(&self) -> bool {
        self.now().is_some() || !self.request.rendered
    }

    fn pages_read(&self) -> Option<Vec<(u32, u32)>> {
        if self.all || self.now().is_none() {
            Some(Vec::new())
        } else {
            words::page_ranges(&self.pages)
        }
    }

    fn ready(&self) -> bool {
        self.printers.is_some() && self.pages_read().is_some()
    }

    fn answer(&self) -> Option<PrintAnswer> {
        let printer = self.now();
        Some(PrintAnswer {
            printer: printer.map(|p| p.name.clone()),
            copies: if printer.is_some() { self.copies } else { 1 },
            pages: self.pages_read()?,
            paper: self.paper.clone(),
            sides: (!self.sides_offered().is_empty() && !self.sides.is_empty())
                .then(|| self.sides.clone()),
            color: printer.filter(|p| p.color).map(|_| self.color),
        })
    }

    /// What the keyboard reaches, in order.
    fn controls(&self) -> Vec<Msg> {
        let mut all = vec![Msg::ChoosePrinter];
        if let Some(p) = self.now() {
            all.extend([
                Msg::Fewer,
                Msg::More,
                Msg::AllPages(true),
                Msg::AllPages(false),
            ]);
            all.push(Msg::ChoosePaper);
            if !self.sides_offered().is_empty() {
                all.push(Msg::ChooseSides);
            }
            if p.color {
                all.extend([Msg::Color(true), Msg::Color(false)]);
            }
        } else if self.paper_matters() {
            all.push(Msg::ChoosePaper);
        }
        all.extend([Msg::Cancel, Msg::Confirm]);
        all
    }

    fn focused(&self, what: &Msg) -> bool {
        let same = |m: &Msg| match (m, what) {
            (Msg::AllPages(a), Msg::AllPages(b)) | (Msg::Color(a), Msg::Color(b)) => a == b,
            _ => std::mem::discriminant(m) == std::mem::discriminant(what),
        };
        let controls = self.controls();
        self.ring.at.and_then(|i| controls.get(i)).is_some_and(same)
    }

    fn label(p: &Printer) -> String {
        if p.info.is_empty() {
            p.name.replace('_', " ")
        } else {
            p.info.clone()
        }
    }

    fn line<'a>(ui: Ui, name: &'a str, control: Element<'a, Msg>) -> Element<'a, Msg> {
        row![container(ui.muted(name).size(13)).width(92), control,]
            .spacing(12)
            .align_y(Alignment::Center)
            .into()
    }

    fn choice(&self, ui: Ui, label: String, open: Msg) -> Element<'_, Msg> {
        let focused = self.focused(&open);
        ui.button(
            format!("{label}  \u{25be}"),
            Kind::Plain,
            Some(open),
            focused,
        )
        .into()
    }

    /// Side by side, the chosen one filled.
    fn pair<'a>(&self, ui: Ui, options: [(&'a str, bool, Msg); 2]) -> Element<'a, Msg> {
        let mut out = row![].spacing(6);
        for (label, on, msg) in options {
            let kind = if on { Kind::Solid } else { Kind::Plain };
            let focused = self.focused(&msg);
            out = out.push(ui.button(label, kind, Some(msg), focused));
        }
        out.into()
    }
}

impl App for Print {
    type Message = Msg;

    fn new(_args: &[String], _cx: &mut Cx<Msg>) -> Self {
        let request = REQUEST.get().cloned().unwrap_or_default();
        Self {
            copies: request.copies.clamp(1, 99),
            request,
            printers: None,
            trouble: None,
            printer: None,
            all: true,
            pages: String::new(),
            paper: PAPERS[0].into(),
            sides: String::new(),
            color: true,
            ring: Ring::default(),
        }
    }

    fn opened(&mut self, _cx: &mut Cx<Msg>) -> Task<Msg> {
        beside(|| Msg::Printers(Cups::new().printers().map_err(|e| e.to_string())))
    }

    fn update(&mut self, message: Msg, cx: &mut Cx<Msg>) -> Task<Msg> {
        match message {
            Msg::Printers(found) => {
                let list = match found {
                    Ok(list) => list,
                    Err(e) => {
                        self.trouble = Some(e);
                        Vec::new()
                    }
                };
                let chosen = self
                    .request
                    .printer
                    .as_ref()
                    .and_then(|n| list.iter().find(|p| &p.name == n))
                    .or_else(|| list.iter().find(|p| p.default))
                    .or_else(|| list.first())
                    .map(|p| p.name.clone());
                self.printers = Some(list);
                self.choose(chosen);
            }
            Msg::ChoosePrinter => {
                let mut items: Vec<Item<Msg>> = self
                    .printers
                    .iter()
                    .flatten()
                    .map(|p| {
                        Item::new(Self::label(p), Msg::Printer(Some(p.name.clone())))
                            .checked(self.printer.as_ref() == Some(&p.name))
                    })
                    .collect();
                items.push(
                    Item::new("Save as PDF", Msg::Printer(None)).checked(self.printer.is_none()),
                );
                cx.menu(items);
            }
            Msg::Printer(name) => self.choose(name),
            Msg::ChoosePaper => cx.menu(
                self.papers()
                    .into_iter()
                    .map(|m| {
                        Item::new(words::paper(&m), Msg::Paper(m.clone())).checked(m == self.paper)
                    })
                    .collect(),
            ),
            Msg::Paper(m) => self.paper = m,
            Msg::ChooseSides => cx.menu(
                self.sides_offered()
                    .into_iter()
                    .map(|(key, label)| {
                        Item::new(label, Msg::Sides(key.into())).checked(key == self.sides)
                    })
                    .collect(),
            ),
            Msg::Sides(s) => self.sides = s,
            Msg::Fewer => self.copies = self.copies.saturating_sub(1).max(1),
            Msg::More => self.copies = (self.copies + 1).min(99),
            Msg::AllPages(all) => {
                self.all = all;
                if !all {
                    return operation::focus(PAGES_ID);
                }
            }
            Msg::Pages(text) => {
                self.pages = text
                    .chars()
                    .filter(|c| c.is_ascii_digit() || " ,-".contains(*c))
                    .take(60)
                    .collect();
            }
            Msg::Color(c) => self.color = c,
            Msg::Confirm => {
                if self.ready()
                    && let Some(answer) = self.answer()
                    && let Ok(line) = serde_json::to_string(&answer)
                {
                    let mut out = std::io::stdout();
                    let _ = writeln!(out, "{line}");
                    let _ = out.flush();
                    cx.close();
                }
            }
            Msg::Cancel => cx.close(),
            Msg::Key(press) => {
                let controls = self.controls();
                match press.key {
                    Key::Named(Named::Escape) => cx.close(),
                    // Leaving the pages field: Enter is for the buttons again.
                    Key::Named(Named::Tab) => {
                        self.ring.key(&press.key, press.modifiers, controls.len(), 1);
                        return operation::focus("print-no-field");
                    }
                    Key::Named(Named::Enter | Named::Space) if !press.captured => {
                        let at = self.ring.at.and_then(|i| controls.get(i).cloned());
                        return match at {
                            Some(m) => self.update(m, cx),
                            None => self.update(Msg::Confirm, cx),
                        };
                    }
                    _ => {
                        self.ring
                            .key(&press.key, press.modifiers, controls.len(), 1);
                    }
                }
            }
        }
        Task::none()
    }

    fn key(&self, press: &KeyPress) -> Option<Msg> {
        Some(Msg::Key(press.clone()))
    }

    fn view<'a>(&'a self, cx: &'a Cx<Msg>) -> Element<'a, Msg> {
        let ui = cx.ui;
        let button = |label: &'static str, kind, msg: Msg, enabled: bool| {
            let focused = self.focused(&msg);
            ui.button(label, kind, enabled.then_some(msg), focused)
        };
        let mut body = column![
            text(self.request.title.as_str())
                .size(15)
                .font(nexus_ui::bold())
                .color(ui.ink()),
            ui.muted(format!("From {}", self.request.app_name)).size(13),
        ]
        .spacing(10);
        if self.printers.is_none() {
            body = body.push(ui.muted("Looking for printers\u{2026}"));
        } else {
            let now = self.now();
            let name = now.map_or_else(|| "Save as PDF".into(), Self::label);
            body = body.push(Self::line(
                ui,
                "Printer",
                self.choice(ui, name, Msg::ChoosePrinter),
            ));
            if let Some(p) = now {
                body = body.push(ui.muted(words::state(p)).size(13));
                let copies = row![
                    button("\u{2212}", Kind::Plain, Msg::Fewer, self.copies > 1),
                    container(ui.text(self.copies.to_string())).center_x(36),
                    button("+", Kind::Plain, Msg::More, self.copies < 99),
                ]
                .spacing(6)
                .align_y(Alignment::Center);
                body = body.push(Self::line(ui, "Copies", copies.into()));
                let mut pages = row![self.pair(
                    ui,
                    [
                        ("All", self.all, Msg::AllPages(true)),
                        ("Some", !self.all, Msg::AllPages(false)),
                    ],
                )]
                .spacing(8)
                .align_y(Alignment::Center);
                if !self.all {
                    pages = pages.push(
                        text_input("1-3, 5", &self.pages)
                            .id(PAGES_ID)
                            .on_input(Msg::Pages)
                            .on_submit(Msg::Confirm)
                            .padding(8)
                            .width(160)
                            .style(ui.field_style(8.0, false)),
                    );
                }
                body = body.push(Self::line(ui, "Pages", pages.into()));
            } else if self.printers.as_ref().is_some_and(Vec::is_empty) {
                body = body.push(
                    ui.muted(
                        self.trouble
                            .as_deref()
                            .unwrap_or("No printer yet. Add one in Settings."),
                    )
                    .size(13),
                );
            }
            if self.paper_matters() {
                body = body.push(Self::line(
                    ui,
                    "Paper",
                    self.choice(ui, words::paper(&self.paper), Msg::ChoosePaper),
                ));
            }
            let sides = self.sides_offered();
            if !sides.is_empty() {
                let label = sides
                    .iter()
                    .find(|s| s.0 == self.sides)
                    .map_or("One side", |s| s.1);
                body = body.push(Self::line(
                    ui,
                    "Print on",
                    self.choice(ui, label.into(), Msg::ChooseSides),
                ));
            }
            if now.is_some_and(|p| p.color) {
                let colour = self.pair(
                    ui,
                    [
                        ("Colour", self.color, Msg::Color(true)),
                        ("Black and white", !self.color, Msg::Color(false)),
                    ],
                );
                body = body.push(Self::line(ui, "Colour", colour));
            }
        }
        let go = if self.now().is_some() {
            "Print"
        } else {
            "Save\u{2026}"
        };
        let bottom = row![
            Space::new().width(Length::Fill),
            button("Cancel", Kind::Plain, Msg::Cancel, true),
            button(go, Kind::Solid, Msg::Confirm, self.ready()),
        ]
        .spacing(8);
        column![
            container(ui.scroll(container(body).padding([8, 20]).width(Length::Fill)))
                .height(Length::Fill),
            container(bottom).padding(16),
        ]
        .into()
    }

    fn title(&self) -> Option<String> {
        Some("Print".into())
    }

    fn debug(&self) -> serde_json::Value {
        serde_json::json!({
            "ready": self.printers.is_some(),
            "printers": self.printers.iter().flatten().map(|p| &p.name).collect::<Vec<_>>(),
            "printer": self.printer,
            "copies": self.copies,
            "paper": self.paper,
            "pages": self.pages,
            "can": self.ready(),
            "focus": self.ring.at,
            "controls": self.controls().len(),
        })
    }
}

fn main() -> ExitCode {
    let mut raw = Vec::new();
    let read = std::io::stdin()
        .take(MAX_IPC_BYTES)
        .read_to_end(&mut raw)
        .ok()
        .and_then(|_| serde_json::from_slice::<PrintRequest>(&raw).ok());
    let Some(request) = read else {
        eprintln!("nexus-portal-print: expected a JSON request on standard input");
        return ExitCode::from(2);
    };
    let _ = REQUEST.set(request);
    let mut info = Info::new("org.nexusos.portal.print", "portal-print", "Print");
    info.size = Size::new(460.0, 520.0);
    info.min_size = Size::new(400.0, 360.0);
    nexus_app::run::<Print>(info)
}
