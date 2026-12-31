//! Clock: world clock, alarms, timers and stopwatch. Alarms and timers ring
//! through `nexus-remind`, so they need no open window.
#![forbid(unsafe_code)]

mod view;

use chrono::{DateTime, Timelike, Utc};
use chrono_tz::Tz;
use iced::{
    Size, Task,
    futures::channel::mpsc,
    keyboard::{Key, key::Named},
    widget::{Id, operation},
};
use nexus_agenda::clock::{self, Alarm, Data, Place, Timer};
use nexus_app::{App, Cx, Info, Item, KeyPress, Tabs};
use nexus_system::sounds::{Effects, Event, Variant};
use serde_json::{Value, json};
use shell_core::icons::IconId;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tab {
    World,
    Alarms,
    Timers,
    Stopwatch,
}

const TABS: [(&str, Tab); 4] = [
    ("World", Tab::World),
    ("Alarms", Tab::Alarms),
    ("Timers", Tab::Timers),
    ("Stopwatch", Tab::Stopwatch),
];

#[derive(Debug, Clone)]
pub enum Msg {
    Tab(Tab),
    Tick(u32),
    Query(String),
    AddFirst,
    AddPlace(Place),
    RemovePlace(usize),
    NewAlarm,
    EditAlarm(usize),
    AlarmOn(usize),
    Hour(String),
    Minute(String),
    Day(u8),
    Label(String),
    Snooze(u32),
    PickSound,
    Sound(String),
    SaveAlarm,
    DeleteAlarm,
    Close,
    Preset(u64),
    Custom(String),
    AddCustom,
    TimerToggle(usize),
    TimerReset(usize),
    TimerRemove(usize),
    WatchToggle,
    Lap,
    WatchReset,
    Key(KeyPress),
}

/// The alarm being written.
pub struct Edit {
    /// Which one, when it is not new.
    pub at: Option<usize>,
    pub hour: String,
    pub minute: String,
    pub days: u8,
    pub label: String,
    pub sound: String,
    pub snooze: u32,
    pub error: bool,
}

pub struct Clock {
    pub data: Data,
    /// The file could not be read: nothing is written over it.
    broken: bool,
    pub tab: Tab,
    pub local: Tz,
    pub h24: bool,
    pub now: DateTime<Utc>,
    /// The row the keyboard is on.
    pub pick: Option<usize>,
    pub query: String,
    pub found: Vec<Place>,
    pub edit: Option<Edit>,
    pub custom: String,
    pub sounds: Vec<Variant>,
    effects: Effects,
    /// Whether the computer can wake itself for an alarm.
    pub wakes: bool,
    /// Only the newest tick counts.
    beat: u32,
}

fn search_id() -> Id {
    Id::new("search")
}

fn hour_id() -> Id {
    Id::new("hour")
}

/// `5` is five minutes, `1:30` a minute and a half, `1:00:00` an hour.
pub fn duration(text: &str) -> Option<u64> {
    let parts: Vec<u64> = text
        .trim()
        .split(':')
        .map(|p| p.parse().ok().filter(|n| *n < 100_000))
        .collect::<Option<_>>()?;
    let seconds = match parts[..] {
        [m] => m * 60,
        [m, s] => m * 60 + s,
        [h, m, s] => h * 3600 + m * 60 + s,
        _ => return None,
    };
    (1..360_000).contains(&seconds).then_some(seconds)
}

impl Clock {
    pub fn now_ms(&self) -> i64 {
        self.now.timestamp_millis()
    }

    fn save(&mut self, cx: &mut Cx<Msg>) {
        if self.broken {
            cx.toast("Not saved: the clock's file is damaged");
            return;
        }
        match clock::save(&self.data) {
            Ok(()) => nexus_agenda::poke(),
            Err(e) => cx.toast(format!("Not saved: {e}")),
        }
    }

    /// Wake at the next moment the picture changes, and not before.
    fn tick(&mut self) -> Task<Msg> {
        self.beat = self.beat.wrapping_add(1);
        let beat = self.beat;
        let now = self.now_ms();
        let timing = self.tab == Tab::Timers && self.data.timers.iter().any(|t| t.running(now));
        let watching = self.tab == Tab::Stopwatch && self.data.watch.started.is_some();
        let (tx, rx) = mpsc::unbounded();
        if watching {
            std::thread::spawn(move || {
                std::thread::sleep(std::time::Duration::from_millis(100));
                let _ = tx.unbounded_send(Msg::Tick(beat));
            });
        } else {
            let at = if timing {
                // When the first of them shows a second less.
                let step = self
                    .data
                    .timers
                    .iter()
                    .filter(|t| t.running(now))
                    .map(|t| (t.left_ms(now) + 999) % 1000 + 1)
                    .min()
                    .unwrap_or(1000);
                self.now + chrono::Duration::milliseconds(step as i64)
            } else if matches!(self.tab, Tab::World | Tab::Alarms) {
                let into = i64::from(self.now.second()) * 1000
                    + i64::from(self.now.timestamp_subsec_millis());
                self.now + chrono::Duration::milliseconds(60_000 - into + 20)
            } else {
                return Task::none();
            };
            std::thread::spawn(move || {
                nexus_agenda::wait_until(at);
                let _ = tx.unbounded_send(Msg::Tick(beat));
            });
        }
        Task::run(rx, |m| m)
    }

    fn open_edit(&mut self, at: Option<usize>) -> Task<Msg> {
        let edit = match at.and_then(|i| self.data.alarms.get(i)) {
            Some(a) => Edit {
                at,
                hour: format!("{:02}", a.hour),
                minute: format!("{:02}", a.minute),
                days: a.days,
                label: a.label.clone(),
                sound: a.sound.clone(),
                snooze: a.snooze,
                error: false,
            },
            None => Edit {
                at: None,
                hour: "07".into(),
                minute: "00".into(),
                days: 0,
                label: String::new(),
                sound: String::new(),
                snooze: 10,
                error: false,
            },
        };
        self.edit = Some(edit);
        operation::focus(hour_id())
    }

    fn save_alarm(&mut self, cx: &mut Cx<Msg>) {
        let Some(e) = &mut self.edit else { return };
        let hour: Option<u8> = e.hour.parse().ok().filter(|h| *h < 24);
        let minute: Option<u8> = e.minute.parse().ok().filter(|m| *m < 60);
        let (Some(hour), Some(minute)) = (hour, minute) else {
            e.error = true;
            return;
        };
        let alarm = Alarm {
            id: match e.at.and_then(|i| self.data.alarms.get(i)) {
                Some(a) => a.id,
                None => self.data.next_id(),
            },
            hour,
            minute,
            days: e.days,
            label: e.label.trim().into(),
            sound: e.sound.clone(),
            snooze: e.snooze,
            on: true,
            since: Utc::now().timestamp(),
        };
        match e.at.and_then(|i| self.data.alarms.get_mut(i)) {
            Some(a) => *a = alarm,
            None => self.data.alarms.push(alarm),
        }
        self.data.alarms.sort_by_key(|a| (a.hour, a.minute));
        self.edit = None;
        self.save(cx);
    }

    /// On, and going to ring.
    pub fn active(&self, a: &Alarm) -> bool {
        a.next_after(self.now, self.local).is_some()
    }

    fn add_timer(&mut self, seconds: u64, cx: &mut Cx<Msg>) {
        if self.data.timers.len() >= 20 {
            cx.toast("Remove a timer first");
            return;
        }
        let mut timer = Timer {
            id: self.data.next_id(),
            seconds,
            ..Timer::default()
        };
        timer.start(self.now_ms());
        self.data.timers.push(timer);
        self.save(cx);
    }

    fn rows(&self) -> usize {
        match self.tab {
            Tab::World => self.data.places.len(),
            Tab::Alarms => self.data.alarms.len(),
            Tab::Timers => self.data.timers.len(),
            Tab::Stopwatch => 0,
        }
    }

    fn typed(&mut self, k: KeyPress, cx: &mut Cx<Msg>) -> Task<Msg> {
        let named = match k.key {
            Key::Named(n) => Some(n),
            _ => None,
        };
        if self.edit.is_some() {
            return match named {
                Some(Named::Tab) if k.modifiers.shift() => operation::focus_previous(),
                Some(Named::Tab) => operation::focus_next(),
                Some(Named::Enter) => self.update(Msg::SaveAlarm, cx),
                _ => Task::none(),
            };
        }
        if k.captured {
            if named == Some(Named::Escape) {
                self.query.clear();
                self.found.clear();
            }
            return Task::none();
        }
        let ch = match &k.key {
            Key::Character(c) => c.as_str(),
            _ => "",
        };
        if let Some(i) = ch.parse::<usize>().ok().filter(|i| (1..=4).contains(i)) {
            return self.update(Msg::Tab(TABS[i - 1].1), cx);
        }
        let n = self.rows();
        match named {
            Some(Named::ArrowDown | Named::Tab) if n > 0 && !k.modifiers.shift() => {
                self.pick = Some(self.pick.map_or(0, |p| (p + 1) % n));
                return Task::none();
            }
            Some(Named::ArrowUp | Named::Tab) if n > 0 => {
                self.pick = Some(self.pick.map_or(n - 1, |p| (p + n - 1) % n));
                return Task::none();
            }
            Some(Named::Escape) => {
                self.pick = None;
                return Task::none();
            }
            _ => {}
        }
        let pick = self.pick.filter(|p| *p < n);
        let msg = match (self.tab, named, ch) {
            (Tab::World, _, "/" | "n") => return operation::focus(search_id()),
            (Tab::World, Some(Named::Delete), _) => pick.map(Msg::RemovePlace),
            (Tab::Alarms, _, "n") => Some(Msg::NewAlarm),
            (Tab::Alarms, Some(Named::Enter), _) => pick.map(Msg::EditAlarm),
            (Tab::Alarms, Some(Named::Space), _) => pick.map(Msg::AlarmOn),
            (Tab::Alarms, Some(Named::Delete), _) => {
                pick.map(|p| {
                    let _ = self.open_edit(Some(p));
                    Msg::DeleteAlarm
                })
            }
            (Tab::Timers, _, "n") => return operation::focus(view::custom_id()),
            (Tab::Timers, Some(Named::Space | Named::Enter), _) => pick.map(Msg::TimerToggle),
            (Tab::Timers, _, "r") => pick.map(Msg::TimerReset),
            (Tab::Timers, Some(Named::Delete), _) => pick.map(Msg::TimerRemove),
            (Tab::Stopwatch, Some(Named::Space | Named::Enter), _) => Some(Msg::WatchToggle),
            (Tab::Stopwatch, _, "l") => Some(Msg::Lap),
            (Tab::Stopwatch, _, "r") => Some(Msg::WatchReset),
            _ => None,
        };
        match msg {
            Some(m) => self.update(m, cx),
            None => Task::none(),
        }
    }
}

impl App for Clock {
    type Message = Msg;

    fn new(args: &[String], cx: &mut Cx<Msg>) -> Self {
        let (data, broken) = match clock::load() {
            Ok(d) => (d, false),
            Err(e) => {
                cx.toast(format!("The clock's file cannot be read: {e}"));
                (Data::default(), true)
            }
        };
        let effects = Effects::start();
        let mut tab = if data.alarms.is_empty() && data.timers.is_empty() {
            Tab::World
        } else {
            Tab::Alarms
        };
        for a in args {
            if let Some(t) = TABS.iter().find(|t| a == &format!("--{}", t.0.to_lowercase())) {
                tab = t.1;
            }
        }
        Self {
            data,
            broken,
            tab,
            local: nexus_agenda::local_tz(),
            h24: nexus_config::load().settings.clock.h24,
            now: Utc::now(),
            pick: None,
            query: String::new(),
            found: Vec::new(),
            edit: None,
            custom: String::new(),
            wakes: nexus_agenda::can_wake(std::path::Path::new(
                &std::env::var("NEXUS_SYSFS").unwrap_or_else(|_| "/sys".into()),
            )),
            sounds: effects.variants(Event::Alarm),
            effects,
            beat: 0,
        }
    }

    fn opened(&mut self, _cx: &mut Cx<Msg>) -> Task<Msg> {
        self.tick()
    }

    fn settings_changed(&mut self, _cx: &mut Cx<Msg>) -> Task<Msg> {
        self.h24 = nexus_config::load().settings.clock.h24;
        Task::none()
    }

    fn update(&mut self, message: Msg, cx: &mut Cx<Msg>) -> Task<Msg> {
        self.now = Utc::now();
        match message {
            Msg::Tick(beat) => {
                if beat == self.beat {
                    self.local = nexus_agenda::local_tz();
                    return self.tick();
                }
            }
            Msg::Tab(t) => {
                self.tab = t;
                self.pick = None;
                return self.tick();
            }
            Msg::Query(q) => {
                self.query = q.chars().take(40).collect();
                self.found = clock::find_city(&self.query);
            }
            Msg::AddFirst => {
                if let Some(p) = self.found.first().cloned() {
                    return self.update(Msg::AddPlace(p), cx);
                }
            }
            Msg::AddPlace(p) => {
                if !self.data.places.contains(&p) && self.data.places.len() < 30 {
                    self.data.places.push(p);
                    self.save(cx);
                }
                self.query.clear();
                self.found.clear();
            }
            Msg::RemovePlace(i) => {
                if i < self.data.places.len() {
                    self.data.places.remove(i);
                    self.pick = None;
                    self.save(cx);
                }
            }
            Msg::NewAlarm => return self.open_edit(None),
            Msg::EditAlarm(i) => return self.open_edit(Some(i)),
            Msg::AlarmOn(i) => {
                let active = self.data.alarms.get(i).is_some_and(|a| self.active(a));
                if let Some(a) = self.data.alarms.get_mut(i) {
                    a.on = !active;
                    a.since = self.now.timestamp();
                    self.save(cx);
                }
            }
            Msg::Hour(s) | Msg::Minute(s) if s.len() > 2 => drop(s),
            Msg::Hour(s) => {
                if let Some(e) = &mut self.edit {
                    e.hour = s;
                    e.error = false;
                }
            }
            Msg::Minute(s) => {
                if let Some(e) = &mut self.edit {
                    e.minute = s;
                    e.error = false;
                }
            }
            Msg::Day(d) => {
                if let Some(e) = &mut self.edit {
                    e.days ^= 1 << d;
                }
            }
            Msg::Label(s) => {
                if let Some(e) = &mut self.edit {
                    e.label = s.chars().take(60).collect();
                }
            }
            Msg::Snooze(m) => {
                if let Some(e) = &mut self.edit {
                    e.snooze = m;
                }
            }
            Msg::PickSound => {
                let now = self.edit.as_ref().map(|e| e.sound.clone()).unwrap_or_default();
                cx.menu(
                    self.sounds
                        .iter()
                        .enumerate()
                        .map(|(i, v)| {
                            // The first is the usual one.
                            let id = if i == 0 { String::new() } else { v.id.clone() };
                            Item::new(v.name.clone(), Msg::Sound(id.clone())).checked(id == now)
                        })
                        .collect(),
                );
            }
            Msg::Sound(id) => {
                if let Some(e) = &mut self.edit {
                    e.sound = id.clone();
                }
                let heard = match self.sounds.first() {
                    Some(first) if id.is_empty() => first.id.clone(),
                    _ => id,
                };
                let _ = self.effects.preview(Event::Alarm, &heard);
            }
            Msg::SaveAlarm => self.save_alarm(cx),
            Msg::DeleteAlarm => {
                if let Some(at) = self.edit.as_ref().and_then(|e| e.at)
                    && at < self.data.alarms.len()
                {
                    self.data.alarms.remove(at);
                    self.edit = None;
                    self.pick = None;
                    self.save(cx);
                }
            }
            Msg::Close => self.edit = None,
            Msg::Preset(s) => {
                self.add_timer(s, cx);
                return self.tick();
            }
            Msg::Custom(s) => self.custom = s.chars().take(9).collect(),
            Msg::AddCustom => match duration(&self.custom) {
                Some(s) => {
                    self.custom.clear();
                    self.add_timer(s, cx);
                    return self.tick();
                }
                None => cx.toast("Type minutes, or 1:30"),
            },
            Msg::TimerToggle(i) => {
                let now = self.now_ms();
                if let Some(t) = self.data.timers.get_mut(i) {
                    if t.running(now) {
                        t.pause(now);
                    } else {
                        t.start(now);
                    }
                    self.save(cx);
                    return self.tick();
                }
            }
            Msg::TimerReset(i) => {
                if let Some(t) = self.data.timers.get_mut(i) {
                    t.reset();
                    self.save(cx);
                }
            }
            Msg::TimerRemove(i) => {
                if i < self.data.timers.len() {
                    self.data.timers.remove(i);
                    self.pick = None;
                    self.save(cx);
                }
            }
            Msg::WatchToggle => {
                let now = self.now_ms();
                self.data.watch.toggle(now);
                self.save(cx);
                return self.tick();
            }
            Msg::Lap => {
                let now = self.now_ms();
                self.data.watch.lap(now);
                self.save(cx);
            }
            Msg::WatchReset => {
                self.data.watch = Default::default();
                self.save(cx);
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
        Some(Tabs {
            labels: TABS.map(|(n, t)| (n.to_owned(), Msg::Tab(t))).to_vec(),
            selected: TABS.iter().position(|t| t.1 == self.tab).unwrap_or(0),
        })
    }

    fn key(&self, press: &KeyPress) -> Option<Msg> {
        Some(Msg::Key(press.clone()))
    }

    fn debug(&self) -> Value {
        let now = self.now_ms();
        json!({
            "tab": format!("{:?}", self.tab),
            "places": self.data.places.iter().map(|p| p.name.clone()).collect::<Vec<_>>(),
            "alarms": self.data.alarms.iter().map(|a| format!(
                "{:02}:{:02} {} {}", a.hour, a.minute, if self.active(a) { "on" } else { "off" }, a.label
            )).collect::<Vec<_>>(),
            "timers": self.data.timers.iter().map(|t| format!(
                "{} {}", t.seconds, if t.running(now) { "running" } else if t.done(now) { "done" } else { "still" }
            )).collect::<Vec<_>>(),
            "running": self.data.watch.started.is_some(),
            "total": self.data.watch.total(now),
            "laps": self.data.watch.laps.len(),
            "editing": self.edit.is_some(),
            "wakes": self.wakes,
            "pick": self.pick,
        })
    }
}

fn main() -> std::process::ExitCode {
    let mut info = Info::new("org.nexusos.Clock", "clock", "Clock");
    info.icon = Some(IconId::Clock);
    info.size = Size::new(680.0, 560.0);
    info.min_size = Size::new(420.0, 420.0);
    nexus_app::run::<Clock>(info)
}

#[cfg(test)]
mod tests {
    use super::duration;

    #[test]
    fn durations_as_typed() {
        assert_eq!(duration("5"), Some(300));
        assert_eq!(duration(" 1:30"), Some(90));
        assert_eq!(duration("1:00:00"), Some(3600));
        for bad in ["", "0", "x", "1:2:3:4", "999999999"] {
            assert_eq!(duration(bad), None, "{bad}");
        }
    }
}
