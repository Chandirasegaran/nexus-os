//! Weather: now, the next hours and ten days for the places the user chose.
//! The app only shows the cache; the weather service does the asking.
#![forbid(unsafe_code)]

mod view;

use iced::{
    Size, Task,
    futures::channel::oneshot,
    keyboard::{Key, key::Named},
    widget::operation,
};
use nexus_app::{App, BarButton, Cx, Dialog, Info, Item, KeyPress};
use nexus_config::{City, Weather};
use nexus_forecast::Cache;
use serde_json::{Value, json};
use std::time::Duration;

pub const FIELD: &str = "find-place";
/// The service decides whether anything is asked; this only gives it the chance.
const AGAIN: Duration = Duration::from_secs(5 * 60);

#[derive(Debug, Clone)]
pub enum Msg {
    Select(usize),
    PickPlace,
    Add,
    Cancel,
    Typed(String),
    Find,
    Found(String, Result<Vec<City>, String>),
    Pick(usize),
    Metric(usize),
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
    Key(KeyPress),
}

pub struct Forecasts {
    pub settings: Weather,
    pub cache: Cache,
    pub selected: usize,
    pub adding: bool,
    pub query: String,
    pub found: Vec<City>,
    pub ring: usize,
    pub message: String,
    /// Temperature, rain or wind in the hours.
    pub metric: usize,
}

/// Run `work` on a thread of its own and send what it gives.
fn away<T: Send + 'static>(
    work: impl FnOnce() -> T + Send + 'static,
    then: impl FnOnce(T) -> Msg + Send + 'static,
) -> Task<Msg> {
    let (tx, rx) = oneshot::channel();
    std::thread::spawn(move || {
        let _ = tx.send(work());
    });
    Task::future(rx).then(move_once(then))
}

/// `Task::then` wants a function it may call again; this one runs once.
fn move_once<T: Send + 'static>(
    then: impl FnOnce(T) -> Msg + Send + 'static,
) -> impl FnMut(Result<T, oneshot::Canceled>) -> Task<Msg> + Send + 'static {
    let mut then = Some(then);
    move |r| match (r, then.take()) {
        (Ok(v), Some(f)) => Task::done(f(v)),
        _ => Task::none(),
    }
}

fn service() -> Task<Msg> {
    away(nexus_forecast::ask, |()| Msg::Read)
}

fn later() -> Task<Msg> {
    away(|| std::thread::sleep(AGAIN), |()| Msg::Again)
}

impl Forecasts {
    pub fn places(&self) -> Vec<City> {
        nexus_forecast::places(&self.settings)
    }

    pub fn place(&self) -> Option<City> {
        self.places().into_iter().nth(self.selected)
    }

    fn read(&mut self) {
        self.settings = nexus_config::load().settings.weather;
        self.cache = nexus_forecast::cache();
        self.selected = self.selected.min(self.places().len().saturating_sub(1));
    }

    fn store(&mut self, cx: &mut Cx<Msg>, change: impl FnOnce(&mut Weather)) {
        let mut all = nexus_config::load().settings;
        change(&mut all.weather);
        match nexus_config::save(&all) {
            Ok(()) => self.settings = all.weather,
            Err(e) => cx.toast(format!("Could not save: {e}")),
        }
    }

    fn add(&mut self) -> Task<Msg> {
        self.adding = true;
        self.query.clear();
        self.found.clear();
        self.message.clear();
        operation::focus(FIELD)
    }

    fn pick(&mut self, i: usize, cx: &mut Cx<Msg>) -> Task<Msg> {
        let Some(city) = self.found.get(i).cloned() else {
            return Task::none();
        };
        if self.places().len() >= nexus_forecast::PLACES {
            cx.toast("Remove a place first: eight are enough");
            return Task::none();
        }
        let at = |c: &City| (c.latitude, c.longitude);
        self.store(cx, |w| {
            if w.city.is_none() {
                w.city = Some(city.clone());
            } else if !nexus_forecast::places(w).iter().any(|c| at(c) == at(&city)) {
                w.places.push(city.clone());
            }
        });
        self.selected = self
            .places()
            .iter()
            .position(|c| at(c) == at(&city))
            .unwrap_or(0);
        self.adding = false;
        service()
    }

    fn typed(&mut self, k: KeyPress, cx: &mut Cx<Msg>) -> Task<Msg> {
        let named = match k.key {
            Key::Named(n) => Some(n),
            _ => None,
        };
        let text = match &k.key {
            Key::Character(c) => c.as_str(),
            _ => "",
        };
        if k.modifiers.control() {
            let msg = match text {
                "f" => Some(Msg::Add),
                "u" => Some(Msg::Units),
                _ => None,
            };
            return msg.map_or(Task::none(), |m| self.update(m, cx));
        }
        if self.adding {
            let n = self.found.len();
            match named {
                Some(Named::Escape) => return self.update(Msg::Cancel, cx),
                Some(Named::ArrowDown) if n > 0 => self.ring = (self.ring + 1) % n,
                Some(Named::ArrowUp) if n > 0 => self.ring = (self.ring + n - 1) % n,
                _ => {}
            }
            return Task::none();
        }
        let n = self.places().len();
        match named {
            Some(Named::ArrowDown) if n > 0 => self.selected = (self.selected + 1) % n,
            Some(Named::ArrowUp) if n > 0 => self.selected = (self.selected + n - 1) % n,
            Some(Named::ArrowLeft) => self.metric = (self.metric + 2) % 3,
            Some(Named::ArrowRight) => self.metric = (self.metric + 1) % 3,
            Some(Named::Delete) if n > 0 => return self.update(Msg::AskRemove, cx),
            Some(Named::Enter) if n == 0 => return self.update(Msg::Add, cx),
            Some(Named::F10) if n > 0 => return self.update(Msg::PlaceMenu, cx),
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
            adding: false,
            query: String::new(),
            found: Vec::new(),
            ring: 0,
            message: String::new(),
            metric: 0,
        };
        app.read();
        app
    }

    fn opened(&mut self, _: &mut Cx<Msg>) -> Task<Msg> {
        Task::batch([service(), later()])
    }

    fn settings_changed(&mut self, _: &mut Cx<Msg>) -> Task<Msg> {
        self.read();
        Task::none()
    }

    fn update(&mut self, message: Msg, cx: &mut Cx<Msg>) -> Task<Msg> {
        match message {
            Msg::Select(i) => {
                self.selected = i;
                self.adding = false;
            }
            Msg::PickPlace => cx.menu(
                self.places()
                    .into_iter()
                    .enumerate()
                    .map(|(i, c)| Item::new(c.name, Msg::Select(i)).checked(i == self.selected))
                    .collect(),
            ),
            Msg::Add => return self.add(),
            Msg::Cancel => self.adding = false,
            Msg::Typed(t) => {
                self.query = t.chars().take(80).collect();
                self.found.clear();
                self.message.clear();
                self.ring = 0;
            }
            Msg::Find => {
                if !self.found.is_empty() {
                    return self.pick(self.ring, cx);
                }
                let name = self.query.trim().to_owned();
                if !name.is_empty() {
                    self.message = "Searching…".into();
                    let asked = self.query.clone();
                    return away(
                        move || nexus_forecast::search(&name),
                        move |r| Msg::Found(asked, r),
                    );
                }
            }
            Msg::Found(asked, result) => {
                // An answer for words that have changed since is dropped.
                if asked == self.query {
                    match result {
                        Ok(found) => {
                            self.message = if found.is_empty() {
                                "No place of that name.".into()
                            } else {
                                String::new()
                            };
                            self.found = found;
                            self.ring = 0;
                        }
                        Err(e) => self.message = e,
                    }
                }
            }
            Msg::Pick(i) => return self.pick(i, cx),
            Msg::Metric(m) => self.metric = m,
            Msg::Units => {
                let f = self.settings.fahrenheit;
                let wind = view::wind_unit(&self.settings.wind).0;
                let mut items = vec![
                    Item::new("Celsius, millimetres", Msg::Fahrenheit(false)).checked(!f),
                    Item::new("Fahrenheit, inches", Msg::Fahrenheit(true)).checked(f),
                ];
                for (id, label, _) in view::WINDS {
                    items.push(
                        Item::new(format!("Wind in {label}"), Msg::Wind(id)).checked(id == wind),
                    );
                }
                cx.menu(items);
            }
            Msg::Fahrenheit(on) => self.store(cx, |w| w.fahrenheit = on),
            Msg::Wind(id) => self.store(cx, |w| w.wind = id.into()),
            Msg::PlaceMenu => {
                let mut items = Vec::new();
                if self.selected > 0 {
                    items.push(Item::new("Show on task bar and lock screen", Msg::MakeMain));
                }
                items.push(Item::new("Remove place", Msg::AskRemove).detail("Del"));
                cx.menu(items);
            }
            Msg::MakeMain => {
                if let Some(city) = self.place() {
                    let others: Vec<City> =
                        self.places().into_iter().filter(|c| *c != city).collect();
                    self.store(cx, |w| {
                        w.city = Some(city);
                        w.places = others;
                    });
                    self.selected = 0;
                }
            }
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
            Msg::Remove => {
                let mut all = self.places();
                if self.selected < all.len() {
                    all.remove(self.selected);
                }
                self.store(cx, |w| {
                    w.city = (!all.is_empty()).then(|| all.remove(0));
                    w.places = all;
                });
                self.selected = 0;
                // The service drops what it had for the place.
                return service();
            }
            Msg::Read => self.read(),
            Msg::Again => {
                self.read();
                return Task::batch([service(), later()]);
            }
            Msg::Key(k) => return self.typed(k, cx),
        }
        Task::none()
    }

    fn view<'a>(&'a self, cx: &'a Cx<Msg>) -> iced::Element<'a, Msg> {
        self.page(cx)
    }

    fn buttons(&self) -> Vec<BarButton<Msg>> {
        let mut all = vec![BarButton {
            glyph: nexus_ui::glyph::PLUS,
            label: "Add a place",
            on: self.adding,
            message: Msg::Add,
        }];
        all.push(BarButton {
            glyph: nexus_ui::glyph::SLIDERS,
            label: "Units",
            on: false,
            message: Msg::Units,
        });
        all
    }

    fn key(&self, press: &KeyPress) -> Option<Msg> {
        Some(Msg::Key(press.clone()))
    }

    fn debug(&self) -> Value {
        let now = self.place().and_then(|c| self.cache.of(&c).cloned());
        json!({
            "places": self.places().iter().map(|c| c.name.clone()).collect::<Vec<_>>(),
            "selected": self.selected,
            "adding": self.adding,
            "found": self.found.iter().map(|c| c.name.clone()).collect::<Vec<_>>(),
            "message": self.message,
            "metric": self.metric,
            "fahrenheit": self.settings.fahrenheit,
            "wind": view::wind_unit(&self.settings.wind).0,
            "temperature": now.as_ref().map(|f| nexus_forecast::degrees(f.temperature, self.settings.fahrenheit)),
            "days": now.map(|f| f.days.len()),
        })
    }
}

fn main() -> std::process::ExitCode {
    let mut info = Info::new("org.nexusos.Weather", "weather", "Weather");
    info.size = Size::new(760.0, 640.0);
    info.min_size = Size::new(360.0, 460.0);
    nexus_app::run::<Forecasts>(info)
}
