//! The window's state and what each message does to it.

use crate::{
    look::{self, Conditions, Look},
    units, view, work,
};
use iced::{
    Task,
    keyboard::{Key, key::Named},
    time::Instant,
    widget::{operation, scrollable::AbsoluteOffset},
};
use nexus_app::{App, BarButton, Cx, Dialog, Item, KeyPress};
use nexus_config::{City, Weather};
use nexus_forecast::{Cache, Forecast};
use serde_json::{Value, json};

#[derive(Debug, Clone)]
pub enum Msg {
    Select(usize),
    PickPlace,
    Add,
    Cancel,
    Typed(String),
    Find,
    Found(u64, Result<Vec<City>, nexus_forecast::Error>),
    Pick(usize),
    Metric(usize),
    Hour(Option<usize>),
    Units,
    Fahrenheit(bool),
    Wind(&'static str),
    PlaceMenu,
    MakeMain,
    AskRemove,
    Remove,
    Keep,
    Read,
    Again,
    Saver(bool),
    Key(KeyPress),
}

/// The place search while it is open.
#[derive(Default)]
pub struct Search {
    pub open: bool,
    pub query: String,
    pub found: Vec<City>,
    pub ring: usize,
    pub message: String,
    /// Counts the words asked for; answers to older ones are dropped.
    asked: u64,
    waiting: bool,
}

pub struct Forecasts {
    pub settings: Weather,
    pub cache: Cache,
    pub selected: usize,
    pub search: Search,
    /// Temperature, rain or wind in the hours.
    pub metric: usize,
    /// The hour the sky shows; `None` is now.
    pub hour: Option<usize>,
    /// The sky fades from the first to the second since `changed`.
    pub from: Look,
    pub to: Look,
    pub changed: Instant,
    /// When the chart began to draw itself in.
    pub drawn: Instant,
    pub saver: bool,
    /// The text size from Settings, so that the sky is painted as sharp.
    pub scale: f32,
}

impl Forecasts {
    pub fn places(&self) -> Vec<City> {
        nexus_forecast::places(&self.settings)
    }

    pub fn place(&self) -> Option<City> {
        self.places().into_iter().nth(self.selected)
    }

    pub fn forecast(&self) -> Option<&Forecast> {
        self.cache.of(&self.place()?)
    }

    /// The sky's weather: the chosen hour, or now.
    fn conditions(&self) -> Conditions {
        let now = nexus_forecast::now();
        let Some(f) = self.forecast() else {
            let at = self.place();
            return Conditions {
                code: 1,
                cloud: 20.0,
                rain: 0.0,
                wind: 8.0,
                from: 270.0,
                unix: now,
                latitude: at.as_ref().map_or(20.0, |c| c.latitude),
                longitude: at.as_ref().map_or(0.0, |c| c.longitude),
            };
        };
        let hour = self.hour.and_then(|i| f.hours.get(i));
        Conditions {
            code: hour.map_or(f.code, |h| h.code),
            cloud: hour.map_or(f.cloud, |h| h.cloud),
            rain: hour.map_or(f.rain, |h| h.rain),
            wind: hour.map_or(f.wind, |h| h.wind),
            from: f.from,
            unix: hour
                .and_then(|h| units::unix_of(&h.time, f.offset))
                .unwrap_or(now),
            latitude: f.latitude,
            longitude: f.longitude,
        }
    }

    /// Start a fade to the sky that is due, from the one now on screen.
    fn turn_sky(&mut self) {
        let next = look::look(&self.conditions());
        if next != self.to {
            let share = self.changed.elapsed().as_secs_f32() / view::FADE.as_secs_f32();
            self.from = look::mix(&self.from, &self.to, share);
            self.to = next;
            self.changed = Instant::now();
        }
    }

    fn read(&mut self) {
        // Two small files of our own; the first frame needs them.
        let all = nexus_config::load().settings;
        self.scale = all.appearance.text_factor() as f32;
        self.settings = all.weather;
        self.cache = nexus_forecast::cache();
        self.selected = self.selected.min(self.places().len().saturating_sub(1));
        let hours = self.forecast().map_or(0, |f| f.hours.len());
        self.hour = self.hour.filter(|h| *h < hours);
        self.turn_sky();
    }

    /// Change the weather settings; a few hundred bytes, written beside and renamed.
    fn store(&mut self, cx: &mut Cx<Msg>, change: impl FnOnce(&mut Weather)) {
        let mut all = nexus_config::load().settings;
        change(&mut all.weather);
        match nexus_config::save(&all) {
            Ok(()) => self.settings = all.weather,
            Err(e) => cx.toast(format!("Could not save: {e}")),
        }
    }

    fn choose(&mut self, place: usize) {
        self.selected = place;
        self.search.open = false;
        self.hour = None;
        self.drawn = Instant::now();
        self.turn_sky();
    }

    fn add(&mut self) -> Task<Msg> {
        self.search = Search {
            open: true,
            asked: self.search.asked + 1,
            ..Search::default()
        };
        operation::focus(view::FIELD)
    }

    fn typed(&mut self, text: String) {
        let s = &mut self.search;
        s.query = text.chars().take(80).collect();
        s.found.clear();
        s.message.clear();
        s.ring = 0;
        s.asked += 1;
        s.waiting = false;
    }

    fn find(&mut self, cx: &mut Cx<Msg>) -> Task<Msg> {
        if !self.search.found.is_empty() {
            return self.pick(self.search.ring, cx);
        }
        let name = self.search.query.trim().to_owned();
        if name.is_empty() || self.search.waiting {
            return Task::none();
        }
        self.search.message = "Searching…".into();
        self.search.waiting = true;
        let asked = self.search.asked;
        work::away(
            move || nexus_forecast::search(&name),
            move |r| Msg::Found(asked, r),
        )
    }

    fn found(&mut self, asked: u64, result: Result<Vec<City>, nexus_forecast::Error>) {
        let s = &mut self.search;
        if asked != s.asked {
            return;
        }
        s.waiting = false;
        s.ring = 0;
        match result {
            Ok(found) => {
                s.message = if found.is_empty() {
                    "No place of that name.".into()
                } else {
                    String::new()
                };
                s.found = found;
            }
            Err(e) => s.message = e.to_string(),
        }
    }

    fn pick(&mut self, i: usize, cx: &mut Cx<Msg>) -> Task<Msg> {
        let Some(city) = self.search.found.get(i).cloned() else {
            return Task::none();
        };
        let at = |c: &City| (c.latitude, c.longitude);
        let known = self.places().iter().any(|c| at(c) == at(&city));
        if !known && self.places().len() >= nexus_forecast::PLACES {
            cx.toast("Remove a place first: eight are enough");
            return Task::none();
        }
        if !known {
            self.store(cx, |w| match w.city {
                None => w.city = Some(city.clone()),
                Some(_) => w.places.push(city.clone()),
            });
        }
        let index = self.places().iter().position(|c| at(c) == at(&city));
        self.choose(index.unwrap_or(0));
        work::service()
    }

    fn units_menu(&self, cx: &mut Cx<Msg>) {
        let f = self.settings.fahrenheit;
        let wind = units::wind_unit(&self.settings.wind).0;
        let mut items = vec![
            Item::new("Celsius, millimetres", Msg::Fahrenheit(false)).checked(!f),
            Item::new("Fahrenheit, inches", Msg::Fahrenheit(true)).checked(f),
        ];
        items.extend(units::WINDS.iter().map(|(id, label, _)| {
            Item::new(format!("Wind in {label}"), Msg::Wind(id)).checked(*id == wind)
        }));
        cx.menu(items);
    }

    fn place_menu(&self, cx: &mut Cx<Msg>) {
        let mut items = Vec::new();
        if self.selected > 0 {
            items.push(Item::new("Show on task bar and lock screen", Msg::MakeMain));
        }
        items.push(Item::new("Remove place", Msg::AskRemove).detail("Del"));
        cx.menu(items);
    }

    fn make_main(&mut self, cx: &mut Cx<Msg>) {
        let Some(city) = self.place() else { return };
        let others: Vec<City> = self.places().into_iter().filter(|c| *c != city).collect();
        self.store(cx, |w| {
            w.city = Some(city);
            w.places = others;
        });
        self.selected = 0;
    }

    fn remove(&mut self, cx: &mut Cx<Msg>) -> Task<Msg> {
        let mut all = self.places();
        if self.selected < all.len() {
            all.remove(self.selected);
        }
        self.store(cx, |w| {
            w.city = (!all.is_empty()).then(|| all.remove(0));
            w.places = all;
        });
        self.choose(0);
        // The service drops what it had for the place.
        work::service()
    }

    /// Show another hour, and keep it in view in the chart.
    fn set_hour(&mut self, hour: Option<usize>) -> Task<Msg> {
        self.hour = hour.filter(|h| *h > 0);
        self.turn_sky();
        let x = self.hour.unwrap_or(0).saturating_sub(4) as f32 * view::HOUR_WIDTH;
        operation::scroll_to(
            view::HOURS,
            AbsoluteOffset {
                x: Some(x),
                y: None,
            },
        )
    }

    fn step_hour(&mut self, by: isize) -> Task<Msg> {
        let last = self
            .forecast()
            .map_or(0, |f| f.hours.len())
            .saturating_sub(1);
        let now = self.hour.unwrap_or(0).saturating_add_signed(by).min(last);
        self.set_hour(Some(now))
    }

    fn shortcut(&mut self, text: &str, cx: &mut Cx<Msg>) -> Task<Msg> {
        let message = match text {
            "f" => Msg::Add,
            "u" => Msg::Units,
            "e" if !self.places().is_empty() => Msg::PlaceMenu,
            _ => return Task::none(),
        };
        self.update(message, cx)
    }

    fn key_pressed(&mut self, k: &KeyPress, cx: &mut Cx<Msg>) -> Task<Msg> {
        let named = match k.key {
            Key::Named(n) => Some(n),
            _ => None,
        };
        let text = match &k.key {
            Key::Character(c) => c.as_str(),
            _ => "",
        };
        if k.modifiers.control() {
            return self.shortcut(text, cx);
        }
        let n = self.places().len();
        if self.search.open || n == 0 {
            return self.search_key(named);
        }
        match named {
            Some(Named::ArrowDown) => self.choose((self.selected + 1) % n),
            Some(Named::ArrowUp) => self.choose((self.selected + n - 1) % n),
            Some(Named::ArrowLeft) => return self.step_hour(-1),
            Some(Named::ArrowRight) => return self.step_hour(1),
            Some(Named::Escape) => return self.set_hour(None),
            Some(Named::Delete) => return self.update(Msg::AskRemove, cx),
            _ => {
                if let Some(m) = text.parse::<usize>().ok().filter(|m| (1..=3).contains(m)) {
                    return self.update(Msg::Metric(m - 1), cx);
                }
            }
        }
        Task::none()
    }

    fn search_key(&mut self, named: Option<Named>) -> Task<Msg> {
        let s = &mut self.search;
        let n = s.found.len();
        match named {
            Some(Named::Escape) => s.open = false,
            Some(Named::ArrowDown) if n > 0 => s.ring = (s.ring + 1) % n,
            Some(Named::ArrowUp) if n > 0 => s.ring = (s.ring + n - 1) % n,
            _ => {}
        }
        Task::none()
    }
}

impl App for Forecasts {
    type Message = Msg;

    fn new(_args: &[String], _: &mut Cx<Msg>) -> Self {
        let mut app = Self {
            settings: Weather::default(),
            cache: Cache::default(),
            selected: 0,
            search: Search::default(),
            metric: 0,
            hour: None,
            from: Look::default(),
            to: Look::default(),
            changed: Instant::now(),
            drawn: Instant::now(),
            saver: false,
            scale: 1.0,
        };
        app.read();
        // The first sky does not fade in from black.
        app.from = app.to;
        app
    }

    fn opened(&mut self, _: &mut Cx<Msg>) -> Task<Msg> {
        let first = if self.places().is_empty() {
            self.add()
        } else {
            Task::none()
        };
        Task::batch([first, work::service(), work::saver(), work::later()])
    }

    fn settings_changed(&mut self, _: &mut Cx<Msg>) -> Task<Msg> {
        self.read();
        // Another program may have added a place.
        if nexus_forecast::stale(&self.settings) {
            return work::service();
        }
        Task::none()
    }

    fn update(&mut self, message: Msg, cx: &mut Cx<Msg>) -> Task<Msg> {
        match message {
            Msg::Select(i) => self.choose(i),
            Msg::PickPlace => cx.menu(
                self.places()
                    .into_iter()
                    .enumerate()
                    .map(|(i, c)| Item::new(c.name, Msg::Select(i)).checked(i == self.selected))
                    .collect(),
            ),
            Msg::Add => return self.add(),
            Msg::Cancel => self.search.open = false,
            Msg::Typed(t) => self.typed(t),
            Msg::Find => return self.find(cx),
            Msg::Found(asked, result) => self.found(asked, result),
            Msg::Pick(i) => return self.pick(i, cx),
            Msg::Metric(m) => {
                if m != self.metric {
                    self.metric = m;
                    self.drawn = Instant::now();
                }
            }
            Msg::Hour(h) => return self.set_hour(h),
            Msg::Units => self.units_menu(cx),
            Msg::Fahrenheit(on) => self.store(cx, |w| w.fahrenheit = on),
            Msg::Wind(id) => self.store(cx, |w| w.wind = id.into()),
            Msg::PlaceMenu => self.place_menu(cx),
            Msg::MakeMain => self.make_main(cx),
            Msg::AskRemove => {
                if let Some(city) = self.place() {
                    cx.dialog(Dialog {
                        title: "Remove this place?".into(),
                        body: city.name,
                        actions: vec![("Cancel", Some(Msg::Keep)), ("Remove", Some(Msg::Remove))],
                    });
                }
            }
            Msg::Keep => {}
            Msg::Remove => return self.remove(cx),
            Msg::Read => self.read(),
            Msg::Again => {
                self.read();
                return Task::batch([work::service(), work::saver(), work::later()]);
            }
            Msg::Saver(on) => self.saver = on,
            Msg::Key(k) => return self.key_pressed(&k, cx),
        }
        Task::none()
    }

    fn page(&self) -> String {
        self.selected.to_string()
    }

    fn view<'a>(&'a self, cx: &'a Cx<Msg>) -> iced::Element<'a, Msg> {
        view::page(self, cx)
    }

    fn buttons(&self) -> Vec<BarButton<Msg>> {
        vec![
            BarButton {
                glyph: nexus_ui::glyph::PLUS,
                label: "Add a place",
                on: self.search.open,
                message: Msg::Add,
            },
            BarButton {
                glyph: nexus_ui::glyph::SLIDERS,
                label: "Units",
                on: false,
                message: Msg::Units,
            },
        ]
    }

    fn key(&self, press: &KeyPress) -> Option<Msg> {
        Some(Msg::Key(press.clone()))
    }

    fn debug(&self) -> Value {
        let now = self.forecast();
        let s = &self.search;
        json!({
            "places": self.places().iter().map(|c| c.name.clone()).collect::<Vec<_>>(),
            "selected": self.selected,
            "adding": s.open,
            "found": s.found.iter().map(|c| c.name.clone()).collect::<Vec<_>>(),
            "message": s.message,
            "metric": self.metric,
            "hour": self.hour,
            "fahrenheit": self.settings.fahrenheit,
            "wind": units::wind_unit(&self.settings.wind).0,
            "temperature": now.map(|f| nexus_forecast::degrees(f.temperature, self.settings.fahrenheit)),
            "days": now.map(|f| f.days.len()),
            "sky": { "stars": self.to.stars, "sun": self.to.sun[2], "rain": self.to.rain,
                     "snow": self.to.snow, "fog": self.to.fog, "storm": self.to.storm },
            "saver": self.saver,
        })
    }
}
