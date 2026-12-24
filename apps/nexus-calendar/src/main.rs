//! Calendar: month, week, day and list views of the `.ics` files in the
//! user's data folder.
#![forbid(unsafe_code)]

mod editor;
mod view;

use chrono::{Datelike, Days, Duration, Months, NaiveDate, NaiveDateTime, Timelike};
use chrono_tz::Tz;
use editor::{Editor, Orig};
use iced::{
    Size, Task,
    futures::channel::mpsc,
    keyboard::{Key, key::Named},
    widget::{Id, operation, scrollable::AbsoluteOffset, text_editor},
};
use nexus_agenda::{
    Prefs, quick,
    store::{self, Agenda, COLOURS, Draft, Item, Scope},
};
use nexus_app::{App, BarButton, Cx, Dialog, Info, KeyPress, Tabs};
use serde_json::{Value, json};
use shell_core::icons::IconId;
use std::{collections::HashSet, path::PathBuf};

const CALENDARS: &str = "M4 6h16v14H4zM4 10h16M8 3v4M16 3v4";
pub const HOUR: f32 = 40.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum View {
    Month,
    Week,
    Day,
    List,
}

#[derive(Debug, Clone)]
pub enum Msg {
    View(View),
    Step(i64),
    Today,
    Select(NaiveDate),
    Open(NaiveDate),
    Edit(usize),
    New(NaiveDate, Option<u32>),
    Quick(String),
    QuickDone,
    Swipe(f32),
    Reload,
    Midnight,
    Menu,
    Toggle(String),
    NewCalendar,
    CalendarName(String),
    CalendarColour(usize),
    CalendarDone,
    WeekStart(chrono::Weekday),
    WeekNumbers,
    ExportPick,
    Export(String),
    Import,
    Field(editor::Field),
    Notes(text_editor::Action),
    Save,
    SaveScope(Scope),
    AskDelete,
    Delete(Scope),
    Close,
    Key(KeyPress),
}

pub struct Calendar {
    pub root: PathBuf,
    pub local: Tz,
    pub prefs: Prefs,
    pub h24: bool,
    pub view: View,
    pub day: NaiveDate,
    pub today: NaiveDate,
    pub agenda: Agenda,
    /// What is on the days shown.
    pub items: Vec<Item>,
    /// The event the keyboard is on.
    pub pick: Option<usize>,
    pub hidden: HashSet<String>,
    pub quick: String,
    pub editor: Option<Editor>,
    pub new_calendar: Option<(String, usize)>,
    /// A file waiting for a yes.
    import: Option<String>,
    /// The file named on the command line.
    open: Option<String>,
    swipe: f32,
}

pub fn now() -> NaiveDateTime {
    chrono::Utc::now()
        .with_timezone(&nexus_agenda::local_tz())
        .naive_local()
}

fn quick_id() -> Id {
    Id::new("quick")
}

pub fn grid_id() -> Id {
    Id::new("hours")
}

fn midnight(local: Tz) -> Task<Msg> {
    let next = now().date().succ_opt().unwrap_or_default();
    let at = nexus_agenda::event::instant(local, next.and_time(Default::default()));
    let (tx, rx) = mpsc::unbounded();
    std::thread::spawn(move || {
        nexus_agenda::wait_until(at);
        let _ = tx.unbounded_send(Msg::Midnight);
    });
    Task::run(rx, |m| m)
}

impl Calendar {
    /// The first and last day of what the view shows.
    pub fn span(&self) -> (NaiveDate, NaiveDate) {
        let day = self.day;
        let add = |d: NaiveDate, n| d.checked_add_days(Days::new(n)).unwrap_or(d);
        match self.view {
            View::Day => (day, day),
            View::Week => {
                let first = self.week_of(day);
                (first, add(first, 6))
            }
            View::Month => {
                let first = self.week_of(day.with_day(1).unwrap_or(day));
                (first, add(first, 41))
            }
            View::List => (day, add(day, 90)),
        }
    }

    pub fn week_of(&self, day: NaiveDate) -> NaiveDate {
        let back = (7 + day.weekday().num_days_from_monday()
            - self.prefs.week_start.num_days_from_monday())
            % 7;
        day.checked_sub_days(Days::new(back.into())).unwrap_or(day)
    }

    fn refresh(&mut self) {
        let (from, to) = self.span();
        self.items = self.agenda.between(from, to, self.local);
        let agenda = &self.agenda;
        let hidden = &self.hidden;
        self.items
            .retain(|i| !hidden.contains(&agenda.series[i.series].calendar));
        self.pick = self.pick.filter(|p| *p < self.items.len());
    }

    fn reload(&mut self) {
        self.agenda = Agenda::load(&self.root);
        self.pick = None;
        self.refresh();
    }

    fn go(&mut self, day: NaiveDate) {
        // Far enough for anyone, and safe for the date arithmetic.
        if (1600..=2999).contains(&day.year()) && day != self.day {
            self.day = day;
            self.pick = None;
            self.refresh();
        }
    }

    fn step(&mut self, by: i64) {
        let months = Months::new(by.unsigned_abs() as u32);
        let day = match self.view {
            View::Month if by < 0 => self.day.checked_sub_months(months),
            View::Month => self.day.checked_add_months(months),
            View::Week => Some(self.day + Duration::days(7 * by)),
            View::Day => Some(self.day + Duration::days(by)),
            View::List => Some(self.day + Duration::days(30 * by)),
        };
        if let Some(day) = day {
            self.go(day);
        }
    }

    /// The events shown that are on `day`.
    pub fn on(&self, day: NaiveDate) -> impl Iterator<Item = (usize, &Item)> {
        self.items
            .iter()
            .enumerate()
            .filter(move |(_, i)| i.at.first_day <= day && i.at.last_day >= day)
    }

    /// The calendar new events go to.
    fn default_calendar(&self) -> String {
        let shown = |n: &str| !self.hidden.contains(n);
        let names = || self.agenda.calendars.iter().map(|c| c.name.as_str());
        names()
            .find(|n| *n == store::FIRST_CALENDAR && shown(n))
            .or_else(|| names().find(|n| shown(n)))
            .unwrap_or(store::FIRST_CALENDAR)
            .to_owned()
    }

    fn open_editor(&mut self, draft: Draft, orig: Option<Orig>) -> Task<Msg> {
        let calendar = orig
            .as_ref()
            .map_or_else(|| self.default_calendar(), |o| o.calendar.clone());
        self.editor = Some(Editor::new(draft, orig, calendar));
        operation::focus(editor::title_id())
    }

    fn edit(&mut self, i: usize) -> Task<Msg> {
        let Some(item) = self.items.get(i) else {
            return Task::none();
        };
        let series = &self.agenda.series[item.series];
        let draft = Draft::of(&item.at.event, item.at.start, item.at.first_day, self.local);
        let orig = Orig {
            path: series.path.clone(),
            uid: series.uid.clone(),
            key: item.at.key,
            draft: draft.clone(),
            repeats: item.at.repeats,
            calendar: series.calendar.clone(),
        };
        self.day = item.at.first_day.max(self.span().0);
        self.open_editor(draft, Some(orig))
    }

    /// Write what the editor holds. `scope` is chosen for a repeating event.
    fn save(&mut self, scope: Option<Scope>, cx: &mut Cx<Msg>) {
        let Some(editor) = &mut self.editor else {
            return;
        };
        let Some(draft) = editor.draft(self.today) else {
            return;
        };
        let result = match &editor.orig {
            None => self
                .ensure_calendar()
                .and_then(|()| {
                    let calendar = &self.editor.as_ref().map(|e| e.calendar.clone());
                    let calendar = calendar.as_deref().unwrap_or(store::FIRST_CALENDAR);
                    store::add(&self.root, calendar, &draft, self.local)
                })
                .map(|_| ()),
            Some(o) => {
                let ruled = draft.rule != o.draft.rule;
                let moved = o.calendar != editor.calendar;
                if draft == o.draft && !moved {
                    self.editor = None;
                    return;
                }
                let scope = match scope {
                    Some(s) => s,
                    None if o.repeats && !ruled && !moved => {
                        cx.dialog(Dialog {
                            title: "Change a repeating event".into(),
                            body: "Change only this one, or all of them?".into(),
                            actions: vec![
                                ("Cancel", None),
                                ("All events", Some(Msg::SaveScope(Scope::All))),
                                ("Only this one", Some(Msg::SaveScope(Scope::One(o.key)))),
                            ],
                        });
                        return;
                    }
                    None => Scope::All,
                };
                store::change(&o.path, &o.uid, scope, &o.draft, &draft, self.local).and_then(|()| {
                    if moved {
                        store::move_to(&self.root, &o.path, &editor.calendar).map(|_| ())
                    } else {
                        Ok(())
                    }
                })
            }
        };
        match result {
            Ok(()) => {
                let day = draft.start.date();
                self.editor = None;
                self.quick.clear();
                self.reload();
                if !(self.span().0..=self.span().1).contains(&day) || self.view == View::Day {
                    self.go(day);
                }
                nexus_agenda::poke();
            }
            Err(e) => {
                if let Some(editor) = &mut self.editor {
                    editor.error = format!("Not saved: {e}");
                }
            }
        }
    }

    fn ensure_calendar(&mut self) -> std::io::Result<()> {
        if self.agenda.calendars.is_empty() {
            store::create_calendar(&self.root, store::FIRST_CALENDAR, COLOURS[0].0)?;
        }
        Ok(())
    }

    fn take_file(&mut self, path: &str, cx: &mut Cx<Msg>) {
        let read = std::fs::metadata(path)
            .map_err(|e| e.to_string())
            .and_then(|m| {
                if m.len() > nexus_agenda::ics::MAX_BYTES as u64 {
                    return Err("The file is too large".into());
                }
                std::fs::read_to_string(path).map_err(|e| e.to_string())
            })
            .and_then(|text| Ok((store::count(&text).map_err(str::to_owned)?, text)));
        match read {
            Ok((0, _)) => cx.toast("No events in that file"),
            Ok((n, text)) => {
                self.import = Some(text);
                let events = if n == 1 { "event" } else { "events" };
                cx.dialog(Dialog {
                    title: format!("Add {n} {events}?"),
                    body: format!("They go into the {} calendar.", self.default_calendar()),
                    actions: vec![("Cancel", None), ("Add", Some(Msg::Import))],
                });
            }
            Err(e) => cx.toast(format!("Cannot open: {e}")),
        }
    }

    fn export(&mut self, name: &str, cx: &mut Cx<Msg>) {
        let Some(home) = std::env::var_os("HOME") else {
            return;
        };
        let dir = PathBuf::from(home).join("Documents");
        let path = (1..1000)
            .map(|n| match n {
                1 => dir.join(format!("{name}.ics")),
                n => dir.join(format!("{name} {n}.ics")),
            })
            .find(|p| !p.exists());
        let done = path.ok_or_else(|| "too many copies".to_owned()).and_then(|p| {
            nexus_config::write_atomic(&p, store::export(&self.root, name).as_bytes())
                .map(|()| p)
                .map_err(|e| e.to_string())
        });
        match done {
            Ok(p) => cx.toast(format!(
                "Saved to Documents/{}",
                p.file_name().unwrap_or_default().to_string_lossy()
            )),
            Err(e) => cx.toast(format!("Not saved: {e}")),
        }
    }

    fn menu(&self, cx: &mut Cx<Msg>) {
        use nexus_app::Item as Row;
        let mut items: Vec<Row<Msg>> = self
            .agenda
            .calendars
            .iter()
            .map(|c| {
                Row::new(c.name.clone(), Msg::Toggle(c.name.clone()))
                    .checked(!self.hidden.contains(&c.name))
            })
            .collect();
        items.push(Row::new("New calendar…", Msg::NewCalendar));
        if !self.agenda.calendars.is_empty() {
            items.push(Row::new("Export a calendar…", Msg::ExportPick));
        }
        for (name, day) in [
            ("Monday", chrono::Weekday::Mon),
            ("Sunday", chrono::Weekday::Sun),
            ("Saturday", chrono::Weekday::Sat),
        ] {
            items.push(
                Row::new(format!("Weeks start on {name}"), Msg::WeekStart(day))
                    .checked(self.prefs.week_start == day),
            );
        }
        items.push(Row::new("Week numbers", Msg::WeekNumbers).checked(self.prefs.week_numbers));
        cx.menu(items);
    }

    fn scroll_hours(&self) -> Task<Msg> {
        if matches!(self.view, View::Week | View::Day) {
            let hour = self
                .items
                .iter()
                .filter(|i| !i.at.event.start.all_day())
                .map(|i| i.at.start.with_timezone(&self.local).hour())
                .min()
                .map_or(7, |h| h.min(7));
            return operation::scroll_to(
                grid_id(),
                AbsoluteOffset {
                    x: 0.0,
                    y: hour as f32 * HOUR,
                },
            );
        }
        Task::none()
    }

    fn typed(&mut self, k: KeyPress, cx: &mut Cx<Msg>) -> Task<Msg> {
        let named = match k.key {
            Key::Named(n) => Some(n),
            _ => None,
        };
        let shift = k.modifiers.shift();
        // A sheet of ours has the keyboard.
        if self.editor.is_some() || self.new_calendar.is_some() {
            return match named {
                Some(Named::Tab) if shift => operation::focus_previous(),
                Some(Named::Tab) => operation::focus_next(),
                Some(Named::Enter) if k.modifiers.control() => self.update(Msg::Save, cx),
                _ => Task::none(),
            };
        }
        if k.captured {
            if named == Some(Named::Escape) {
                self.quick.clear();
            }
            return Task::none();
        }
        let ch = match &k.key {
            Key::Character(c) => c.as_str(),
            _ => "",
        };
        let msg = match (named, ch) {
            (Some(Named::PageUp), _) => Msg::Step(-1),
            (Some(Named::PageDown), _) => Msg::Step(1),
            (Some(Named::Home), _) | (_, "t") => Msg::Today,
            (_, "1" | "m") => Msg::View(View::Month),
            (_, "2" | "w") => Msg::View(View::Week),
            (_, "3" | "d") => Msg::View(View::Day),
            (_, "4" | "l") => Msg::View(View::List),
            (_, "n") => Msg::New(self.day, None),
            (_, "/" | "q") => return operation::focus(quick_id()),
            (Some(Named::Delete), _) => match self.pick {
                Some(i) => {
                    let task = self.edit(i);
                    let _ = self.update(Msg::AskDelete, cx);
                    return task;
                }
                None => return Task::none(),
            },
            (Some(Named::Enter), _) => match self.pick {
                Some(i) => Msg::Edit(i),
                None => Msg::New(self.day, None),
            },
            (Some(Named::Escape), _) => {
                self.pick = None;
                return Task::none();
            }
            (Some(Named::Tab), _) => {
                // Through the events of the day; the list through all.
                let at: Vec<usize> = match self.view {
                    View::List => (0..self.items.len()).collect(),
                    _ => self.on(self.day).map(|(i, _)| i).collect(),
                };
                let n = at.len();
                let now = self.pick.and_then(|p| at.iter().position(|x| *x == p));
                let next = match now {
                    Some(i) if shift => (i + n - 1) % n.max(1),
                    Some(i) => (i + 1) % n.max(1),
                    None if shift => n.saturating_sub(1),
                    None => 0,
                };
                self.pick = at.get(next).copied();
                return Task::none();
            }
            (Some(Named::ArrowLeft), _) => Msg::Select(self.day - Duration::days(1)),
            (Some(Named::ArrowRight), _) => Msg::Select(self.day + Duration::days(1)),
            (Some(Named::ArrowUp), _) if self.view == View::Month => {
                Msg::Select(self.day - Duration::days(7))
            }
            (Some(Named::ArrowDown), _) if self.view == View::Month => {
                Msg::Select(self.day + Duration::days(7))
            }
            (Some(Named::ArrowUp), _) if self.view == View::List => {
                let up = self.pick.map_or(0, |p| p.saturating_sub(1));
                self.pick = (!self.items.is_empty()).then_some(up);
                return Task::none();
            }
            (Some(Named::ArrowDown), _) if self.view == View::List => {
                let down = self.pick.map_or(0, |p| p + 1);
                let last = self.items.len().checked_sub(1);
                self.pick = last.map(|l| down.min(l));
                return Task::none();
            }
            _ => return Task::none(),
        };
        self.update(msg, cx)
    }
}

impl App for Calendar {
    type Message = Msg;

    fn new(args: &[String], cx: &mut Cx<Msg>) -> Self {
        let loaded = nexus_config::load();
        let local = nexus_agenda::local_tz();
        let today = now().date();
        let root = store::root().unwrap_or_else(|| PathBuf::from("/nonexistent"));
        let mut calendar = Self {
            agenda: Agenda::load(&root),
            root,
            local,
            prefs: Prefs::of(&loaded.table),
            h24: loaded.settings.clock.h24,
            view: View::Month,
            day: today,
            today,
            items: Vec::new(),
            pick: None,
            hidden: HashSet::new(),
            quick: String::new(),
            editor: None,
            new_calendar: None,
            import: None,
            swipe: 0.0,
            open: args.iter().find(|a| !a.starts_with("--")).cloned(),
        };
        calendar.refresh();
        if !calendar.agenda.broken.is_empty() {
            cx.toast(format!(
                "{} calendar files could not be read",
                calendar.agenda.broken.len()
            ));
        }
        calendar
    }

    fn opened(&mut self, cx: &mut Cx<Msg>) -> Task<Msg> {
        let (tx, rx) = mpsc::unbounded();
        let watched = nexus_agenda::watch(vec![self.root.clone()], move || {
            let _ = tx.unbounded_send(Msg::Reload);
        });
        if let Err(e) = watched {
            eprintln!("nexus-calendar: cannot watch the calendars: {e}");
        }
        if let Some(file) = self.open.take() {
            self.take_file(&file, cx);
        }
        // Reminders of files put there by hand are set now.
        nexus_agenda::poke();
        Task::batch([Task::run(rx, |m| m), midnight(self.local)])
    }

    fn reuse(&mut self, args: &[String], cx: &mut Cx<Msg>) -> Option<Task<Msg>> {
        let file = args.iter().find(|a| !a.starts_with("--"));
        if let Some(file) = file {
            self.take_file(file, cx);
        }
        Some(Task::none())
    }

    fn settings_changed(&mut self, _cx: &mut Cx<Msg>) -> Task<Msg> {
        let loaded = nexus_config::load();
        self.prefs = Prefs::of(&loaded.table);
        self.h24 = loaded.settings.clock.h24;
        self.refresh();
        Task::none()
    }

    fn update(&mut self, message: Msg, cx: &mut Cx<Msg>) -> Task<Msg> {
        match message {
            Msg::View(v) => {
                self.view = v;
                self.pick = None;
                self.refresh();
                return self.scroll_hours();
            }
            Msg::Step(by) => self.step(by),
            Msg::Today => self.go(self.today),
            Msg::Select(d) => self.go(d),
            Msg::Open(d) => {
                self.go(d);
                return self.update(Msg::View(View::Day), cx);
            }
            Msg::Edit(i) => return self.edit(i),
            Msg::New(day, hour) => {
                let at = match hour {
                    Some(h) => day.and_hms_opt(h, 0, 0),
                    None if day == self.today => day.and_hms_opt((now().hour() + 1).min(23), 0, 0),
                    None => day.and_hms_opt(9, 0, 0),
                };
                if let Some(at) = at {
                    return self.open_editor(Draft::new(at), None);
                }
            }
            Msg::Quick(text) => self.quick = text.chars().take(200).collect(),
            Msg::QuickDone => {
                if !self.quick.trim().is_empty() {
                    let draft = quick::parse(&self.quick, now(), self.day);
                    return self.open_editor(draft, None);
                }
            }
            Msg::Swipe(x) => {
                // A change of direction starts over.
                if x * self.swipe < 0.0 {
                    self.swipe = 0.0;
                }
                self.swipe += x;
                if self.swipe.abs() >= 120.0 {
                    let by = if self.swipe > 0.0 { -1 } else { 1 };
                    self.swipe = 0.0;
                    self.step(by);
                }
            }
            Msg::Reload => self.reload(),
            Msg::Midnight => {
                let was = self.today;
                self.local = nexus_agenda::local_tz();
                self.today = now().date();
                if self.day == was {
                    self.day = self.today;
                }
                self.refresh();
                return midnight(self.local);
            }
            Msg::Menu => self.menu(cx),
            Msg::Toggle(name) => {
                if !self.hidden.remove(&name) {
                    self.hidden.insert(name);
                }
                self.refresh();
            }
            Msg::NewCalendar => {
                self.new_calendar = Some((String::new(), self.agenda.calendars.len() % COLOURS.len()));
                return operation::focus(editor::title_id());
            }
            Msg::CalendarName(n) => {
                if let Some(c) = &mut self.new_calendar {
                    c.0 = n.chars().take(40).collect();
                }
            }
            Msg::CalendarColour(i) => {
                if let Some(c) = &mut self.new_calendar {
                    c.1 = i;
                }
            }
            Msg::CalendarDone => {
                let Some((name, colour)) = &self.new_calendar else {
                    return Task::none();
                };
                let taken = store::folder_name(name)
                    .is_none_or(|n| self.agenda.calendars.iter().any(|c| c.name == n));
                if taken {
                    cx.toast("Choose another name");
                    return Task::none();
                }
                match self.ensure_calendar_and(name.clone(), COLOURS[*colour].0) {
                    Ok(name) => {
                        self.new_calendar = None;
                        self.reload();
                        if let Some(e) = &mut self.editor {
                            e.calendar = name;
                        }
                    }
                    Err(e) => cx.toast(format!("Not made: {e}")),
                }
            }
            Msg::WeekStart(day) => {
                self.prefs.week_start = day;
                if let Err(e) = self.prefs.save() {
                    cx.toast(format!("Not saved: {e}"));
                }
                self.refresh();
            }
            Msg::WeekNumbers => {
                self.prefs.week_numbers = !self.prefs.week_numbers;
                if let Err(e) = self.prefs.save() {
                    cx.toast(format!("Not saved: {e}"));
                }
            }
            Msg::ExportPick => cx.menu(
                self.agenda
                    .calendars
                    .iter()
                    .map(|c| nexus_app::Item::new(c.name.clone(), Msg::Export(c.name.clone())))
                    .collect(),
            ),
            Msg::Export(name) => self.export(&name, cx),
            Msg::Import => {
                let Some(text) = self.import.take() else {
                    return Task::none();
                };
                let calendar = self.default_calendar();
                let done = self
                    .ensure_calendar()
                    .and_then(|()| store::import(&self.root, &calendar, &text));
                match done {
                    Ok(n) => cx.toast(format!("Added {n}")),
                    Err(e) => cx.toast(format!("Not added: {e}")),
                }
                self.reload();
                nexus_agenda::poke();
            }
            Msg::Field(f) => {
                if let Some(e) = &mut self.editor {
                    e.set(f);
                }
            }
            Msg::Notes(action) => {
                if let Some(e) = &mut self.editor {
                    e.notes.perform(action);
                }
            }
            Msg::Save => {
                if self.new_calendar.is_some() {
                    return self.update(Msg::CalendarDone, cx);
                }
                self.save(None, cx);
            }
            Msg::SaveScope(scope) => self.save(Some(scope), cx),
            Msg::AskDelete => {
                let Some(o) = self.editor.as_ref().and_then(|e| e.orig.as_ref()) else {
                    return Task::none();
                };
                let mut actions = vec![("Cancel", None)];
                let body = if o.repeats {
                    actions.push(("All events", Some(Msg::Delete(Scope::All))));
                    actions.push(("Only this one", Some(Msg::Delete(Scope::One(o.key)))));
                    "This event repeats."
                } else {
                    actions.push(("Delete", Some(Msg::Delete(Scope::All))));
                    "This cannot be undone."
                };
                cx.dialog(Dialog {
                    title: "Delete event?".into(),
                    body: body.into(),
                    actions,
                });
            }
            Msg::Delete(scope) => {
                let Some(o) = self.editor.as_ref().and_then(|e| e.orig.as_ref()) else {
                    return Task::none();
                };
                match store::delete(&o.path, &o.uid, scope) {
                    Ok(()) => {
                        self.editor = None;
                        self.reload();
                        nexus_agenda::poke();
                    }
                    Err(e) => cx.toast(format!("Not deleted: {e}")),
                }
            }
            Msg::Close => {
                if self.new_calendar.take().is_none() {
                    self.editor = None;
                }
            }
            Msg::Key(k) => return self.typed(k, cx),
        }
        Task::none()
    }

    fn view<'a>(&'a self, cx: &'a Cx<Msg>) -> iced::Element<'a, Msg> {
        self.page(cx)
    }

    fn modal<'a>(&'a self, cx: &'a Cx<Msg>) -> Option<(iced::Element<'a, Msg>, Msg)> {
        self.sheet(cx).map(|s| (s, Msg::Close))
    }

    fn tabs(&self) -> Option<Tabs<Msg>> {
        let all = [
            ("Month", View::Month),
            ("Week", View::Week),
            ("Day", View::Day),
            ("List", View::List),
        ];
        Some(Tabs {
            labels: all.map(|(n, v)| (n.to_owned(), Msg::View(v))).to_vec(),
            selected: all.iter().position(|a| a.1 == self.view).unwrap_or(0),
        })
    }

    fn buttons(&self) -> Vec<BarButton<Msg>> {
        vec![BarButton {
            glyph: CALENDARS,
            label: "Calendars",
            on: false,
            message: Msg::Menu,
        }]
    }

    fn key(&self, press: &KeyPress) -> Option<Msg> {
        Some(Msg::Key(press.clone()))
    }

    fn debug(&self) -> Value {
        let line = |i: &Item| {
            let t = i.at.start.with_timezone(&self.local);
            let time = if i.at.event.start.all_day() {
                "all day".to_owned()
            } else {
                t.format("%H:%M").to_string()
            };
            format!("{} {time} {}", i.at.first_day, i.at.event.title)
        };
        json!({
            "view": format!("{:?}", self.view),
            "day": self.day.to_string(),
            "today": self.today.to_string(),
            "events": self.items.iter().map(line).collect::<Vec<_>>(),
            "pick": self.pick,
            "calendars": self.agenda.calendars.iter().map(|c| c.name.clone()).collect::<Vec<_>>(),
            "quick": self.quick,
            "editor": self.editor.as_ref().map(Editor::debug),
            "week_numbers": self.prefs.week_numbers,
        })
    }
}

impl Calendar {
    fn ensure_calendar_and(&mut self, name: String, colour: &str) -> std::io::Result<String> {
        self.ensure_calendar()?;
        store::create_calendar(&self.root, &name, colour)
    }
}

fn main() -> std::process::ExitCode {
    let mut info = Info::new("org.nexusos.Calendar", "calendar", "Calendar");
    info.icon = Some(IconId::Calendar);
    info.size = Size::new(900.0, 640.0);
    info.min_size = Size::new(480.0, 420.0);
    nexus_app::run::<Calendar>(info)
}
