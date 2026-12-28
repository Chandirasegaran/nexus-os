//! The window: one row for each download. It is drawn again only when a
//! download says that something changed.

use std::{
    process::Command,
    sync::{Arc, OnceLock},
};

use iced::{
    Alignment, Element, Length, Task,
    futures::channel::mpsc::{UnboundedSender, unbounded},
    widget::{column, container, progress_bar, row, text},
};
use nexus_app::{App, Cx, Dialog, Kind, Ui};
use nexus_get::{
    Options, State,
    service::{self, Downloads, Row},
};
use nexus_ui::glyph;
use serde_json::{Value, json};

#[derive(Debug, Clone, Copy)]
pub enum Msg {
    Changed,
    Pause(u64),
    Resume(u64),
    Cancel(u64),
    Again(u64),
    Open(u64),
    Remove(u64),
    AskClose,
    StopAndClose,
}

static CHANGES: OnceLock<UnboundedSender<Msg>> = OnceLock::new();

pub struct Get {
    downloads: Arc<Downloads>,
    rows: Vec<Row>,
}

/// The percent of all that is under way.
fn overall(rows: &[Row]) -> Option<u8> {
    let (done, total) = rows
        .iter()
        .filter(|r| !r.status.state.is_over())
        .filter_map(|r| Some((r.status.done, r.status.total?)))
        .fold((0, 0), |a, b| {
            (a.0 + u128::from(b.0), a.1 + u128::from(b.1))
        });
    (total > 0).then(|| (done.min(total) * 100 / total) as u8)
}

fn size(bytes: u64) -> String {
    match bytes {
        0..1_000_000 => format!("{} kB", bytes / 1000),
        1_000_000..1_000_000_000 => format!("{:.0} MB", bytes as f64 / 1e6),
        _ => format!("{:.1} GB", bytes as f64 / 1e9),
    }
}

/// `Cable and Home`.
fn joined(names: &[String]) -> String {
    match names {
        [] => String::new(),
        [one] => one.clone(),
        [most @ .., last] => format!("{} and {last}", most.join(", ")),
    }
}

/// What a row says below its bar.
fn words(row: &Row) -> String {
    let s = &row.status;
    let percent = s
        .percent()
        .map_or_else(|| size(s.done), |p| format!("{p} %"));
    match s.state {
        State::Starting => "Starting".into(),
        State::Running => {
            let mut out = percent;
            if s.speed > 0 {
                out += &format!(" · {}/s", size(s.speed));
            }
            if !s.carried.is_empty() {
                out += &format!(" · {}", joined(&s.carried));
            }
            out
        }
        State::Paused if s.resumable => format!("Paused at {percent}"),
        State::Paused => "Paused. It starts again from the beginning".into(),
        State::Held => "Finishing".into(),
        State::Done => format!("Done · {}", size(s.done)),
        State::Cancelled => "Cancelled".into(),
        State::Failed(_) | State::Refused(_) if row.given_back => {
            "Firefox is downloading it instead".into()
        }
        State::Failed(t) | State::Refused(t) => t.words(),
    }
}

impl Get {
    fn row<'a>(&'a self, row: &'a Row, ui: Ui) -> Element<'a, Msg> {
        let s = &row.status;
        let id = row.id;
        let button = |label: &'static str, message: Msg| {
            ui.button(label, Kind::Raised, Some(message), false)
        };
        let mut head = row![
            container(
                text(s.name.clone())
                    .color(ui.ink())
                    .wrapping(text::Wrapping::None)
            )
            .width(Length::Fill)
            .clip(true)
        ]
        .align_y(Alignment::Center);
        if s.state.is_over() {
            head = head.push(
                ui.icon_button(
                    ui.symbol(glyph::CLOSE, 16.0),
                    Some(Msg::Remove(id)),
                    false,
                    false,
                )
                .width(28)
                .height(28),
            );
        }
        let mut all = column![head].spacing(8);
        if !s.state.is_over() {
            let part = f32::from(s.percent().unwrap_or(0));
            let (track, bar) = (ui.line(), ui.accent());
            all = all.push(progress_bar(0.0..=100.0, part).girth(6).style(move |_| {
                progress_bar::Style {
                    background: track.into(),
                    bar: bar.into(),
                    border: iced::border::rounded(3),
                }
            }));
        }
        all = all.push(ui.muted(words(row)).size(13));
        let mut buttons = row![].spacing(8);
        match s.state {
            State::Starting | State::Running => {
                buttons = buttons
                    .push(button("Pause", Msg::Pause(id)))
                    .push(button("Cancel", Msg::Cancel(id)));
            }
            State::Paused => {
                buttons = buttons
                    .push(button("Go on", Msg::Resume(id)))
                    .push(button("Cancel", Msg::Cancel(id)));
            }
            State::Done => buttons = buttons.push(button("Open folder", Msg::Open(id))),
            _ if row.again => buttons = buttons.push(button("Try again", Msg::Again(id))),
            _ => {}
        }
        if !matches!(s.state, State::Held | State::Cancelled) && !row.given_back {
            all = all.push(buttons);
        }
        ui.well(all.padding(12), 12.0).width(Length::Fill).into()
    }
}

impl App for Get {
    type Message = Msg;

    fn new(_args: &[String], _: &mut Cx<Msg>) -> Self {
        let downloads = Downloads::new(nexus_get::lines::system(), Options::default(), || {
            if let Some(tx) = CHANGES.get() {
                let _ = tx.unbounded_send(Msg::Changed);
            }
        });
        Self {
            downloads,
            rows: Vec::new(),
        }
    }

    /// Only the one process that shows the window gets here.
    fn opened(&mut self, _cx: &mut Cx<Msg>) -> Task<Msg> {
        let (tx, rx) = unbounded();
        if CHANGES.set(tx).is_err() {
            return Task::none();
        }
        match service::socket_path() {
            Some(path) => {
                if let Err(e) = service::serve(&path, self.downloads.clone()) {
                    eprintln!("nexus-get: Firefox cannot hand downloads over: {e}");
                }
            }
            None => eprintln!("nexus-get: no runtime folder"),
        }
        Task::run(rx, |m| m)
    }

    fn update(&mut self, message: Msg, cx: &mut Cx<Msg>) -> Task<Msg> {
        match message {
            Msg::Changed => {}
            Msg::AskClose => cx.dialog(Dialog {
                title: "Stop the downloads?".into(),
                body: "Closing this window stops them. Minimize it to let them go on.".into(),
                // The last one is what Enter does.
                actions: vec![
                    ("Stop and close", Some(Msg::StopAndClose)),
                    ("Keep open", None),
                ],
            }),
            Msg::Pause(id) => self.downloads.pause(id),
            Msg::Resume(id) => self.downloads.resume(id),
            Msg::Cancel(id) => self.downloads.cancel(id),
            Msg::Again(id) => self.downloads.again(id),
            Msg::Remove(id) => self.downloads.remove(id),
            Msg::Open(id) => {
                if let Some(row) = self.rows.iter().find(|r| r.id == id) {
                    match Command::new("xdg-open").arg(&row.folder).spawn() {
                        Ok(mut child) => {
                            std::thread::spawn(move || child.wait());
                        }
                        Err(e) => cx.toast(format!("The folder did not open: {e}")),
                    }
                }
            }
            Msg::StopAndClose => {
                self.downloads.stop_all();
                cx.close();
            }
        }
        self.rows = self.downloads.rows();
        Task::none()
    }

    fn view<'a>(&'a self, cx: &'a Cx<Msg>) -> Element<'a, Msg> {
        let ui = cx.ui;
        if self.rows.is_empty() {
            return container(ui.muted("No downloads"))
                .center(Length::Fill)
                .into();
        }
        let mut all = column![].spacing(10).padding(12);
        for row in self.rows.iter().rev() {
            all = all.push(self.row(row, ui));
        }
        ui.scroll(all).height(Length::Fill).into()
    }

    /// The percent comes first, so that the task bar shows it.
    fn title(&self) -> Option<String> {
        Some(match overall(&self.rows) {
            Some(p) => format!("{p} % · Downloads"),
            None => "Downloads".into(),
        })
    }

    fn may_close(&self) -> Option<Msg> {
        // Asked in `update`, where a dialog can be made.
        self.downloads.busy().then_some(Msg::AskClose)
    }

    fn reuse(&mut self, _args: &[String], _: &mut Cx<Msg>) -> Option<Task<Msg>> {
        Some(Task::none())
    }

    fn debug(&self) -> Value {
        json!({
            "title": self.title(),
            "rows": self.rows.iter().map(|r| json!({
                "name": r.status.name,
                "words": words(r),
                "percent": r.status.percent(),
                "done": r.status.state == State::Done,
                "paused": r.status.state == State::Paused,
            })).collect::<Vec<_>>(),
        })
    }
}
