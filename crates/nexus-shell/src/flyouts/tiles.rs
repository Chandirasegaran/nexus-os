//! The tiles of quick settings: their order and sizes, and editing them, as on
//! Android. The list is kept in `[quick_settings] tiles`; names this version
//! does not know and tiles whose hardware is missing keep their place.

use super::strip::{Strip, Swipe};
use crate::app::Message;
use iced::{
    Alignment, Element, Length, Point, Rectangle, Size,
    widget::{column, container, mouse_area, pin, row, stack, text},
};
use nexus_config::Tile;
use nexus_motion::Spring;
use nexus_ui::{Ui, glyph, status as art, tokens::size};
use std::{
    collections::HashMap,
    time::{Duration, Instant},
};

/// Every tile there is, with its name on screen.
pub const ALL: [(&str, &str); 23] = [
    ("wifi", "Wi-Fi"),
    ("ethernet", "Ethernet"),
    ("bluetooth", "Bluetooth"),
    ("hotspot", "Hotspot"),
    ("boost", "Net boost"),
    ("airplane", "Aeroplane mode"),
    ("dnd", "Do not disturb"),
    ("focus", "Focus"),
    ("dark", "Dark mode"),
    ("night", "Night light"),
    ("power", "Power mode"),
    ("vpn", "VPN"),
    ("screens", "Screens"),
    ("microphone", "Microphone"),
    ("camera", "Camera access"),
    ("micaccess", "Mic access"),
    ("location", "Location"),
    ("keyboard", "Keyboard light"),
    ("osk", "Keyboard"),
    ("limit", "80% limit"),
    ("saver", "Battery saver"),
    ("cast", "Cast"),
    ("record", "Screen recording"),
];

pub fn label(id: &str) -> &'static str {
    ALL.iter().find(|t| t.0 == id).map_or("", |t| t.1)
}

/// The list before the user has changed it. The wired network has a tile of its
/// own from the start only where there is no Wi-Fi.
pub fn default_list(has_wifi: bool) -> Vec<Tile> {
    [
        "wifi",
        "ethernet",
        "bluetooth",
        "hotspot",
        "boost",
        "airplane",
        "dnd",
        "dark",
        "night",
        "camera",
        "micaccess",
        "location",
        "power",
        "vpn",
        "screens",
        "cast",
        "keyboard",
        "focus",
    ]
    .into_iter()
    .filter(|id| !has_wifi || *id != "ethernet")
    .map(|id| Tile {
        name: id.into(),
        wide: true,
    })
    .collect()
}

pub fn list(saved: &[Tile], has_wifi: bool) -> Vec<Tile> {
    if saved.is_empty() {
        default_list(has_wifi)
    } else {
        saved.to_vec()
    }
}

/// The user's tiles that can be shown now, each once.
pub fn shown(list: &[Tile], available: &[&str]) -> Vec<Tile> {
    let mut out: Vec<Tile> = Vec::new();
    for tile in list {
        if available.contains(&tile.name.as_str()) && !out.iter().any(|t| t.name == tile.name) {
            out.push(tile.clone());
        }
    }
    out
}

/// What can be added.
pub fn more(list: &[Tile], available: &[&str]) -> Vec<Tile> {
    ALL.iter()
        .map(|t| t.0)
        .filter(|id| available.contains(id) && !list.iter().any(|t| t.name == *id))
        .map(|id| Tile {
            name: id.into(),
            wide: true,
        })
        .collect()
}

/// Put `name` before the `at`th shown tile, adding it if it is new.
pub fn place(list: &mut Vec<Tile>, name: &str, at: usize, available: &[&str]) {
    let wide = list.iter().find(|t| t.name == name).is_none_or(|t| t.wide);
    list.retain(|t| t.name != name);
    let before = shown(list, available).get(at).map(|t| t.name.clone());
    let index = before
        .and_then(|b| list.iter().position(|t| t.name == b))
        .unwrap_or(list.len());
    list.insert(
        index,
        Tile {
            name: name.into(),
            wide,
        },
    );
}

/// Take `name` away; the last shown tile stays.
pub fn remove(list: &mut Vec<Tile>, name: &str, available: &[&str]) -> bool {
    let shown = shown(list, available);
    if shown.len() <= 1 || !shown.iter().any(|t| t.name == name) {
        return false;
    }
    list.retain(|t| t.name != name);
    true
}

pub fn resize(list: &mut [Tile], name: &str) {
    for tile in list.iter_mut().filter(|t| t.name == name) {
        tile.wide = !tile.wide;
    }
}

const GAP_X: f32 = 8.0;

/// Where each tile goes in rows `width` wide: a wide one takes half a row, a
/// small one a quarter. Returns the places and the height used.
pub fn layout(wide: &[bool], width: f32) -> (Vec<Rectangle>, f32) {
    let unit = (width - 3.0 * GAP_X) / 4.0;
    let (mut column, mut y) = (0, 0.0);
    let mut out = Vec::new();
    for &wide in wide {
        let units = if wide { 2 } else { 1 };
        if column + units > 4 {
            column = 0;
            y += size::TILE_HEIGHT + size::TILE_GAP;
        }
        let w = if wide { 2.0 * unit + GAP_X } else { unit };
        out.push(Rectangle::new(
            Point::new(column as f32 * (unit + GAP_X), y),
            Size::new(w, size::TILE_HEIGHT),
        ));
        column += units;
    }
    let height = if out.is_empty() {
        0.0
    } else {
        y + size::TILE_HEIGHT
    };
    (out, height)
}

/// Rows of tiles on one page.
pub const ROWS: usize = 4;
/// Between one page and the next.
const BETWEEN: f32 = 16.0;
/// The height of a page's four rows, and of the dots under the pages.
pub const PAGE_HEIGHT: f32 = ROWS as f32 * (size::TILE_HEIGHT + size::TILE_GAP) - size::TILE_GAP;
pub const DOTS_HEIGHT: f32 = 18.0;
const DOT: f32 = 18.0;

/// How far apart pages `width` wide lie.
pub fn stride(width: f32) -> f32 {
    width + BETWEEN
}

/// A place from `layout` as a page and a place on it. Rows are whole, so a
/// wide tile is never split.
pub fn paged(mut place: Rectangle) -> (usize, Rectangle) {
    let row = (place.y / (size::TILE_HEIGHT + size::TILE_GAP)).round() as usize;
    place.y -= (row / ROWS * ROWS) as f32 * (size::TILE_HEIGHT + size::TILE_GAP);
    (row / ROWS, place)
}

/// The page each of these tiles is on.
pub fn pages_of(wide: &[bool]) -> Vec<usize> {
    layout(wide, 340.0)
        .0
        .into_iter()
        .map(|r| paged(r).0)
        .collect()
}

pub fn page_count(wide: &[bool]) -> usize {
    pages_of(wide).last().map_or(1, |p| p + 1)
}

/// The height the tiles take: the same on every page.
pub fn area_height(wide: &[bool]) -> f32 {
    if page_count(wide) > 1 {
        PAGE_HEIGHT
    } else {
        layout(wide, 340.0).1
    }
}

/// A page's dot; the current one is longer.
pub fn dot(ui: Ui, current: bool) -> Element<'static, Message> {
    let fill = if current { ui.ink() } else { ui.line() };
    let mark = container(iced::widget::Space::new())
        .width(if current { 14.0 } else { 6.0 })
        .height(6)
        .style(move |_| container::Style {
            background: Some(fill.into()),
            border: iced::border::rounded(3),
            ..container::Style::default()
        });
    container(mark).center_x(DOT).center_y(DOTS_HEIGHT).into()
}

/// What a press in the edit view meant.
#[derive(Debug, Clone, PartialEq)]
pub enum Touch {
    Down,
    Move(Point),
    Up,
}

const HEAD: f32 = 24.0;
/// The corner that adds or removes, and the edge that changes the size.
const BADGE: f32 = 20.0;
const HANDLE: f32 = 14.0;
/// A press that moves less than this is not a drag.
const SLOP: f32 = 4.0;

#[derive(Debug)]
struct Drag {
    name: String,
    wide: bool,
    from_more: bool,
    start: Point,
    /// From the tile's corner to the pointer.
    grab: iced::Vector,
    moved: bool,
}

/// The tiles as they are being edited.
#[derive(Debug, Default)]
pub struct Edit {
    pub list: Vec<Tile>,
    available: Vec<&'static str>,
    width: f32,
    cursor: Point,
    drag: Option<Drag>,
    /// The tile the keyboard is on, counting yours and then the others.
    pub focus: usize,
    /// The keyboard has been used, so its place is ringed.
    pub keys: bool,
    /// Picked up with Space.
    pub picked: bool,
    /// Asking whether to reset.
    pub confirm: bool,
    /// The last change in words.
    pub said: String,
    /// The page of your tiles on show.
    pub page: usize,
    /// The side the dragged tile is held at, and the number of that hold.
    edge: i32,
    holds: u64,
    /// A hold that has just begun, to be timed.
    pub hold: Option<u64>,
    springs: HashMap<String, (Spring, Spring)>,
    born: Option<Instant>,
    still: bool,
}

struct Scene {
    /// (tile, place, is one of yours)
    tiles: Vec<(Tile, Rectangle, bool)>,
    /// Pages of your tiles.
    pages: usize,
    more_head: f32,
    height: f32,
}

impl Edit {
    pub fn new(list: Vec<Tile>, available: Vec<&'static str>, width: f32, still: bool) -> Self {
        let mut edit = Edit {
            list,
            available,
            width,
            born: Some(Instant::now()),
            still,
            ..Edit::default()
        };
        edit.settle();
        edit
    }

    pub fn offer(&mut self, available: Vec<&'static str>) {
        self.available = available;
        self.settle();
    }

    fn now(&self) -> Duration {
        self.born.map_or(Duration::ZERO, |b| b.elapsed())
    }

    fn yours(&self) -> Vec<Tile> {
        shown(&self.list, &self.available)
    }

    fn others(&self) -> Vec<Tile> {
        more(&self.list, &self.available)
    }

    /// Where everything is, the dragged tile left where it would be dropped.
    fn scene(&self, yours: Vec<Tile>, others: Vec<Tile>) -> Scene {
        let wide: Vec<bool> = yours.iter().map(|t| t.wide).collect();
        let (places, _) = layout(&wide, self.width);
        let pages = page_count(&wide);
        let high = area_height(&wide) + if pages > 1 { DOTS_HEIGHT } else { 0.0 };
        let mut tiles: Vec<(Tile, Rectangle, bool)> = yours
            .into_iter()
            .zip(places)
            .map(|(t, r)| {
                let (page, mut r) = paged(r);
                r.x += (page as f32 - self.page as f32) * stride(self.width);
                r.y += HEAD;
                (t, r, true)
            })
            .collect();
        let more_head = HEAD + high + 10.0;
        let wide: Vec<bool> = others.iter().map(|t| t.wide).collect();
        let (places, high) = layout(&wide, self.width);
        tiles.extend(others.into_iter().zip(places).map(|(t, mut r)| {
            r.y += more_head + HEAD;
            (t, r, false)
        }));
        Scene {
            tiles,
            pages,
            more_head,
            height: more_head + HEAD + high.max(HEAD),
        }
    }

    pub fn pages(&self) -> usize {
        page_count(&self.yours().iter().map(|t| t.wide).collect::<Vec<_>>())
    }

    pub fn turn(&mut self, to: isize) {
        self.page = to.clamp(0, self.pages() as isize - 1) as usize;
        self.settle();
    }

    /// Show the page the keyboard is on.
    fn follow(&mut self) {
        let wide: Vec<bool> = self.yours().iter().map(|t| t.wide).collect();
        if let Some(&page) = pages_of(&wide).get(self.focus) {
            self.page = page;
        }
        self.settle();
    }

    /// Page Up and Down: the first tile of the page beside this one.
    pub fn page_key(&mut self, step: isize) {
        self.keys = true;
        self.turn(self.page as isize + step);
        let wide: Vec<bool> = self.yours().iter().map(|t| t.wide).collect();
        if let Some(first) = pages_of(&wide).iter().position(|p| *p == self.page) {
            self.focus = first;
        }
    }

    /// The tile has been held at the edge long enough.
    pub fn held(&mut self, hold: u64) {
        if hold != self.holds || self.edge == 0 || self.drag.is_none() {
            return;
        }
        let before = self.page;
        self.turn(self.page as isize + self.edge as isize);
        if self.page != before {
            self.holds += 1;
            self.hold = Some(self.holds);
        }
    }

    /// Which edge of your tiles a dragged one is at.
    fn watch_edge(&mut self) {
        const NEAR: f32 = 28.0;
        let at = self.cursor;
        let dragging = self.drag.as_ref().is_some_and(|d| d.moved);
        let inside = at.y >= HEAD && at.y < HEAD + PAGE_HEIGHT;
        let edge = match (dragging && inside && self.pages() > 1, at.x) {
            (true, x) if x < NEAR => -1,
            (true, x) if x > self.width - NEAR => 1,
            _ => 0,
        };
        if edge != self.edge {
            self.edge = edge;
            self.holds += 1;
            self.hold = (edge != 0).then_some(self.holds);
        }
    }

    /// The list as it would be if the dragged tile were dropped now.
    fn preview(&self) -> Vec<Tile> {
        let mut list = self.list.clone();
        let Some(drag) = self.drag.as_ref().filter(|d| d.moved) else {
            return list;
        };
        let scene = self.scene(self.yours(), self.others());
        if self.cursor.y > scene.more_head {
            if !drag.from_more {
                remove(&mut list, &drag.name, &self.available);
            }
            return list;
        }
        // The place whose middle is nearest the pointer.
        let count = self.yours().iter().filter(|t| t.name != drag.name).count();
        let far = |at: usize| {
            let mut next = list.clone();
            place(&mut next, &drag.name, at, &self.available);
            if drag.from_more {
                for t in next.iter_mut().filter(|t| t.name == drag.name) {
                    t.wide = drag.wide;
                }
            }
            let scene = self.scene(shown(&next, &self.available), Vec::new());
            let d = scene
                .tiles
                .iter()
                .find(|t| t.0.name == drag.name)
                .map_or(f32::MAX, |t| t.1.center().distance(self.cursor));
            (d, next)
        };
        (0..=count)
            .map(far)
            .min_by(|a, b| a.0.total_cmp(&b.0))
            .map_or(list, |best| best.1)
    }

    /// Send every tile to its place.
    fn settle(&mut self) {
        self.page = self.page.min(self.pages() - 1);
        let now = self.now();
        let list = self.preview();
        let scene = self.scene(shown(&list, &self.available), more(&list, &self.available));
        for (tile, rect, _) in scene.tiles {
            let (x, y) = (f64::from(rect.x), f64::from(rect.y));
            match self.springs.get_mut(&tile.name) {
                Some(s) => {
                    if (s.0.target() - x).abs() > 0.5 {
                        s.0.retarget(x, now);
                    }
                    if (s.1.target() - y).abs() > 0.5 {
                        s.1.retarget(y, now);
                    }
                }
                None => {
                    self.springs.insert(
                        tile.name,
                        (
                            Spring::tuned(x, x, now, 20.0, 0.85),
                            Spring::tuned(y, y, now, 20.0, 0.85),
                        ),
                    );
                }
            }
        }
    }

    pub fn animating(&self) -> bool {
        let now = self.now();
        !self.still
            && self
                .springs
                .values()
                .any(|s| !s.0.is_done(now) || !s.1.is_done(now))
    }

    fn say(&mut self, name: &str, what: &str) {
        let yours = self.yours();
        self.said = match yours.iter().position(|t| t.name == name) {
            Some(at) => format!("{} {what}, {} of {}", label(name), at + 1, yours.len()),
            None => format!("{} {what}", label(name)),
        };
        if std::env::var_os("NEXUS_DEBUG_SEARCH").is_some() {
            eprintln!("nexus-shell: tiles: {}", self.said);
        }
    }

    /// The pointer or a finger. Returns whether the list changed.
    pub fn touch(&mut self, touch: Touch) -> bool {
        match touch {
            Touch::Move(at) => {
                self.cursor = at;
                if let Some(drag) = &mut self.drag {
                    drag.moved |= drag.start.distance(at) > SLOP;
                }
                self.watch_edge();
                self.settle();
                false
            }
            Touch::Down => {
                let at = self.cursor;
                let scene = self.scene(self.yours(), self.others());
                let dots = HEAD + PAGE_HEIGHT;
                if scene.pages > 1 && at.y >= dots && at.y < dots + DOTS_HEIGHT {
                    let first = (self.width - scene.pages as f32 * DOT) / 2.0;
                    let page = ((at.x - first) / DOT).floor();
                    if page >= 0.0 && (page as usize) < scene.pages {
                        self.turn(page as isize);
                    }
                    return false;
                }
                let Some((tile, r, mine)) = scene.tiles.into_iter().find(|t| t.1.contains(at))
                else {
                    return false;
                };
                let right = r.x + r.width;
                if at.x >= right - BADGE && at.y < r.y + BADGE {
                    return if mine {
                        self.take_out(&tile.name)
                    } else {
                        self.put_in(&tile.name)
                    };
                }
                if mine && at.x >= right - HANDLE {
                    resize(&mut self.list, &tile.name);
                    let wide = !tile.wide;
                    self.say(&tile.name, if wide { "made wide" } else { "made small" });
                    self.settle();
                    return true;
                }
                self.drag = Some(Drag {
                    name: tile.name,
                    wide: tile.wide,
                    from_more: !mine,
                    start: at,
                    grab: at - r.position(),
                    moved: false,
                });
                false
            }
            Touch::Up => {
                self.edge = 0;
                self.holds += 1;
                let Some(drag) = self.drag.as_ref() else {
                    return false;
                };
                let (name, moved) = (drag.name.clone(), drag.moved);
                if !moved {
                    self.drag = None;
                    return false;
                }
                let next = self.preview();
                let dropped = self.cursor - self.drag.take().map_or(iced::Vector::ZERO, |d| d.grab);
                // It settles from where it was let go.
                let now = self.now();
                if let Some(s) = self.springs.get_mut(&name) {
                    let (x, y) = (f64::from(dropped.x), f64::from(dropped.y));
                    *s = (
                        Spring::tuned(x, s.0.target(), now, 20.0, 0.85),
                        Spring::tuned(y, s.1.target(), now, 20.0, 0.85),
                    );
                }
                let changed = next != self.list;
                self.list = next;
                self.say(&name, "dropped");
                self.settle();
                changed
            }
        }
    }

    fn take_out(&mut self, name: &str) -> bool {
        let done = remove(&mut self.list, name, &self.available);
        self.say(
            name,
            if done {
                "removed"
            } else {
                "stays: the last tile"
            },
        );
        self.settle();
        done
    }

    fn put_in(&mut self, name: &str) -> bool {
        let at = self.yours().len();
        place(&mut self.list, name, at, &self.available);
        self.say(name, "added");
        self.settle();
        true
    }

    fn all(&self) -> Vec<(Tile, bool)> {
        let yours = self.yours().into_iter().map(|t| (t, true));
        yours
            .chain(self.others().into_iter().map(|t| (t, false)))
            .collect()
    }

    /// The tile the keyboard is on.
    fn focused(&self) -> Option<(Tile, bool)> {
        self.all().into_iter().nth(self.focus)
    }

    /// An arrow: choose, or carry the picked tile. Returns whether the list
    /// changed.
    pub fn arrow(&mut self, step: isize) -> bool {
        self.keys = true;
        let count = self.all().len();
        if count == 0 {
            return false;
        }
        if !self.picked {
            self.focus = (self.focus as isize + step).clamp(0, count as isize - 1) as usize;
            if let Some((t, _)) = self.focused() {
                self.say(&t.name, "chosen");
            }
            self.follow();
            return false;
        }
        let Some((tile, true)) = self.focused() else {
            return false;
        };
        let yours = self.yours().len();
        let to = (self.focus as isize + step).clamp(0, yours as isize - 1) as usize;
        if to == self.focus {
            return false;
        }
        place(&mut self.list, &tile.name, to, &self.available);
        self.focus = to;
        self.say(&tile.name, "moved");
        self.follow();
        true
    }

    /// Space: pick up, or put down.
    pub fn pick(&mut self) {
        if let Some((tile, true)) = self.focused() {
            self.picked = !self.picked;
            let what = if self.picked { "picked up" } else { "put down" };
            self.say(&tile.name, what);
        }
    }

    pub fn delete(&mut self) -> bool {
        match self.focused() {
            Some((tile, true)) => {
                self.picked = false;
                let done = self.take_out(&tile.name);
                self.focus = self.focus.min(self.yours().len().saturating_sub(1));
                done
            }
            _ => false,
        }
    }

    pub fn add(&mut self) -> bool {
        match self.focused() {
            Some((tile, false)) => {
                let done = self.put_in(&tile.name);
                self.focus = self.yours().len() - 1;
                done
            }
            _ => false,
        }
    }

    pub fn resize_focused(&mut self) -> bool {
        let Some((tile, true)) = self.focused() else {
            return false;
        };
        resize(&mut self.list, &tile.name);
        let wide = !tile.wide;
        self.say(&tile.name, if wide { "made wide" } else { "made small" });
        self.settle();
        true
    }

    pub fn view<'a>(
        &self,
        ui: Ui,
        on: &dyn Fn(&str) -> bool,
        touched: fn(Touch) -> Message,
        swiped: fn(Swipe) -> Message,
    ) -> Element<'a, Message> {
        let now = self.now();
        let preview = self.preview();
        let scene = self.scene(
            shown(&preview, &self.available),
            more(&preview, &self.available),
        );
        let focused = self.focused().filter(|_| self.keys).map(|t| t.0.name);
        let dragged = self.drag.as_ref().filter(|d| d.moved);
        let heading = |words: &'static str, y: f32| -> Element<'a, Message> {
            pin(ui.muted(words).size(13).font(nexus_ui::bold()))
                .position(Point::new(2.0, y + 2.0))
                .into()
        };
        // Tiles of later pages lie past the edge, where they are cut off.
        let wide = self.width + scene.pages as f32 * stride(self.width);
        let mut layers: Vec<Element<'a, Message>> = vec![
            container(iced::widget::Space::new())
                .width(wide)
                .height(scene.height)
                .into(),
            heading("Your tiles", 0.0),
            heading("More tiles", scene.more_head),
        ];
        if !scene.tiles.iter().any(|t| !t.2) {
            layers.push(
                pin(ui.muted("Nothing else to add").size(13))
                    .position(Point::new(2.0, scene.more_head + HEAD))
                    .into(),
            );
        }
        let mut lifted = None;
        for (tile, rect, mine) in scene.tiles {
            let (mut x, mut y) = (rect.x, rect.y);
            if !self.still
                && let Some(s) = self.springs.get(&tile.name)
            {
                (x, y) = (s.0.value(now) as f32, s.1.value(now) as f32);
            }
            let up = dragged.is_some_and(|d| d.name == tile.name);
            if let Some(d) = dragged.filter(|_| up) {
                let at = self.cursor - d.grab;
                (x, y) = (at.x, at.y);
            }
            let ring = focused.as_deref() == Some(tile.name.as_str());
            let face = face(
                ui,
                &tile,
                rect.width,
                on(&tile.name),
                mine,
                up || ring && self.picked,
                ring,
            );
            let layer: Element<'a, Message> = pin(face).position(Point::new(x, y)).into();
            if up {
                lifted = Some(layer);
            } else {
                layers.push(layer);
            }
        }
        if scene.pages > 1 {
            let first = (self.width - scene.pages as f32 * DOT) / 2.0;
            for i in 0..scene.pages {
                let at = Point::new(first + i as f32 * DOT, HEAD + PAGE_HEIGHT);
                layers.push(pin(dot(ui, i == self.page)).position(at).into());
            }
        }
        layers.extend(lifted);
        let area = stack(layers).width(wide).height(scene.height);
        let area = Strip::new(area, self.width, scene.height, swiped)
            .wheel_over(HEAD + PAGE_HEIGHT + DOTS_HEIGHT);
        mouse_area(area)
            .on_move(move |p| touched(Touch::Move(p)))
            .on_press(touched(Touch::Down))
            .on_release(touched(Touch::Up))
            .interaction(iced::mouse::Interaction::Grab)
            .into()
    }
}

/// One tile while editing: it switches nothing.
#[allow(clippy::too_many_arguments)]
fn face<'a>(
    ui: Ui,
    tile: &Tile,
    width: f32,
    on: bool,
    mine: bool,
    lifted: bool,
    ring: bool,
) -> Element<'a, Message> {
    let fill = if on && mine {
        ui.accent()
    } else {
        ui.panel_fill()
    };
    let ink = if on && mine { ui.on_accent() } else { ui.ink() };
    let solid = iced::Color { a: 1.0, ..ink };
    let icon = art::picture(
        art::tile(&tile.name, on, 1.0, solid, fill),
        size::TILE_ICON,
        size::TILE_ICON,
        ink.a,
    );
    let mut content = row![icon].spacing(8).align_y(Alignment::Center);
    if tile.wide {
        content = content.push(
            text(label(&tile.name))
                .size(13)
                .color(ink)
                .wrapping(text::Wrapping::Word),
        );
    }
    let body = container(content)
        .padding(iced::Padding {
            left: if tile.wide { 12.0 } else { 0.0 },
            right: if tile.wide { 16.0 } else { 0.0 },
            ..iced::Padding::ZERO
        })
        .align_x(if tile.wide {
            Alignment::Start
        } else {
            Alignment::Center
        })
        .center_y(Length::Fill)
        .width(width)
        .height(size::TILE_HEIGHT)
        .clip(true);
    let edge = if ring { ui.ink() } else { ui.line() };
    let shadow = if lifted {
        ui.shadow()
    } else {
        iced::Shadow::default()
    };
    let body = body.style(move |_| container::Style {
        background: Some(fill.into()),
        border: iced::Border {
            radius: size::TILE_RADIUS.into(),
            width: if ring { 2.0 } else { 1.0 },
            color: edge,
        },
        shadow,
        ..container::Style::default()
    });
    let (dot, ground) = (ui.ink(), ui.surface());
    let badge = container(glyph::line(
        if mine { "M6 12h12" } else { glyph::PLUS },
        14.0,
        ground,
    ))
    .center(16.0)
    .style(move |_| container::Style {
        background: Some(dot.into()),
        border: iced::border::rounded(8),
        ..container::Style::default()
    });
    let mut layers = vec![
        Element::from(body),
        pin(badge).position(Point::new(width - 17.0, 1.0)).into(),
    ];
    if mine {
        let grip = ink.scale_alpha(0.55);
        let handle = container(column![])
            .width(4)
            .height(18)
            .style(move |_| container::Style {
                background: Some(grip.into()),
                border: iced::border::rounded(2),
                ..container::Style::default()
            });
        layers.push(pin(handle).position(Point::new(width - 8.0, 24.0)).into());
    }
    stack(layers).width(width).height(size::TILE_HEIGHT).into()
}

#[cfg(test)]
mod tests {
    use super::*;

    const HAVE: [&str; 6] = ["wifi", "bluetooth", "dnd", "dark", "night", "microphone"];

    fn names(list: &[Tile]) -> Vec<&str> {
        list.iter().map(|t| t.name.as_str()).collect()
    }

    fn of(ids: &[&str]) -> Vec<Tile> {
        ids.iter()
            .map(|id| Tile {
                name: (*id).into(),
                wide: true,
            })
            .collect()
    }

    #[test]
    fn move_add_remove_resize() {
        let mut list = of(&["wifi", "from-the-future", "vpn", "dnd", "dark"]);
        place(&mut list, "dark", 0, &HAVE);
        assert_eq!(
            names(&list),
            ["dark", "wifi", "from-the-future", "vpn", "dnd"]
        );
        assert_eq!(names(&shown(&list, &HAVE)), ["dark", "wifi", "dnd"]);
        place(&mut list, "night", 9, &HAVE);
        assert_eq!(names(&list).last(), Some(&"night"));
        assert_eq!(names(&more(&list, &HAVE)), ["bluetooth", "microphone"]);
        assert!(remove(&mut list, "wifi", &HAVE));
        resize(&mut list, "dnd");
        assert!(!list.iter().find(|t| t.name == "dnd").unwrap().wide);
        // What cannot be shown stays where it was.
        assert!(names(&list).contains(&"vpn"));
        assert!(names(&list).contains(&"from-the-future"));
        let mut one = of(&["vpn", "dnd"]);
        assert!(!remove(&mut one, "dnd", &HAVE), "one tile stays");
    }

    #[test]
    fn an_empty_list_is_the_default() {
        assert_eq!(list(&[], true), default_list(true));
        assert!(!names(&default_list(true)).contains(&"ethernet"));
        assert_eq!(names(&default_list(false))[1], "ethernet");
        assert_eq!(list(&of(&["dark"]), true), of(&["dark"]));
    }

    #[test]
    fn small_tiles_are_two_in_the_place_of_one() {
        let (places, height) = layout(&[true, false, false, false, true], 340.0);
        assert_eq!(places[0].width, 166.0);
        assert_eq!(places[1].width, 79.0);
        assert_eq!(places[2].x + places[2].width, 340.0);
        assert_eq!(places[3].y, 57.0);
        assert_eq!(places[4].y, 57.0);
        assert_eq!(height, 107.0);
    }

    fn every() -> Vec<&'static str> {
        ALL.iter().map(|t| t.0).collect()
    }

    #[test]
    fn four_rows_a_page() {
        assert_eq!(page_count(&[true; 8]), 1);
        assert_eq!(page_count(&[true; 9]), 2);
        assert_eq!(page_count(&[false; 16]), 1);
        assert_eq!(page_count(&[true; 17]), 3);
        // A wide tile that does not fit the row goes whole to the next.
        let mut wide = vec![true; 7];
        wide.extend([false, true]);
        assert_eq!(pages_of(&wide)[7..], [0, 1]);
        // The height is that of four rows whichever page is shown.
        assert_eq!(area_height(&[true; 9]), PAGE_HEIGHT);
        assert_eq!(area_height(&[true; 17]), PAGE_HEIGHT);
        assert_eq!(area_height(&[true; 3]), 107.0);
        let list = default_list(true);
        let mut edit = Edit::new(list.clone(), every(), 340.0, true);
        assert_eq!(edit.pages(), page_count(&vec![true; list.len()]));
        let high = |e: &Edit| e.scene(e.yours(), e.others()).height;
        let first = high(&edit);
        edit.turn(1);
        assert_eq!((edit.page, high(&edit)), (1, first));
    }

    #[test]
    fn drag_to_the_next_page() {
        let list = default_list(true);
        let mut edit = Edit::new(list.clone(), every(), 340.0, true);
        edit.touch(Touch::Move(Point::new(40.0, HEAD + 10.0)));
        edit.touch(Touch::Down);
        edit.touch(Touch::Move(Point::new(335.0, HEAD + 10.0)));
        let hold = edit.hold.take().expect("held at the edge");
        edit.held(hold);
        assert_eq!(edit.page, 1);
        edit.touch(Touch::Move(Point::new(200.0, HEAD + 10.0)));
        assert!(edit.touch(Touch::Up));
        let after = names(&edit.list);
        assert!(after.iter().position(|n| *n == "wifi").unwrap() >= 8);
        // The others keep their order.
        let rest: Vec<&str> = after.iter().copied().filter(|n| *n != "wifi").collect();
        assert_eq!(rest, names(&list)[1..]);
        // A hold that has ended turns nothing.
        edit.held(hold);
        assert_eq!(edit.page, 1);
    }

    #[test]
    fn drag_and_keys_reorder() {
        let mut edit = Edit::new(of(&["wifi", "dnd", "dark"]), HAVE.to_vec(), 340.0, true);
        // Drag "dark" (second row) to the first place.
        edit.touch(Touch::Move(Point::new(40.0, HEAD + 70.0)));
        edit.touch(Touch::Down);
        edit.touch(Touch::Move(Point::new(40.0, HEAD + 10.0)));
        assert!(edit.touch(Touch::Up));
        assert_eq!(names(&edit.list), ["dark", "wifi", "dnd"]);
        // The corner removes.
        edit.touch(Touch::Move(Point::new(160.0, HEAD + 5.0)));
        assert!(edit.touch(Touch::Down));
        assert_eq!(names(&edit.list), ["wifi", "dnd"]);
        // The edge changes the size.
        edit.touch(Touch::Move(Point::new(160.0, HEAD + 40.0)));
        assert!(edit.touch(Touch::Down));
        assert!(!edit.list[0].wide);
        // Keyboard: pick up and move.
        edit.focus = 0;
        edit.pick();
        assert!(edit.arrow(1));
        edit.pick();
        assert_eq!(names(&edit.list), ["dnd", "wifi"]);
        assert_eq!(edit.said, "Wi-Fi put down, 2 of 2");
        assert!(edit.delete());
        assert_eq!(names(&edit.list), ["dnd"]);
        assert!(!edit.delete(), "one tile stays");
        edit.focus = 1;
        assert!(edit.add());
        assert_eq!(edit.list.len(), 2);
    }
}
