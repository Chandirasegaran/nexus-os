//! The places at the side: folders, pins, trash, disks and network.

use crate::app::{Files, Msg};
use crate::disks::{self, Disk};
use crate::draw::{self, Renderer};
use crate::store::{Prefs, user_dir};
use crate::tab::Place;
use iced::advanced::widget::{Tree, tree};
use iced::advanced::{Clipboard, Layout, Shell, Widget, layout, renderer};
use iced::futures::channel::mpsc::unbounded;
use iced::{Color, Element, Event, Length, Point, Rectangle, Size, Task, mouse, window};
use nexus_app::{Cx, Item};
use nexus_disks::health::Reading;
use nexus_fs::Env;
use nexus_ui::{Ui, glyph};
use serde_json::{Value, json};
use std::path::PathBuf;

const ROW: f32 = 32.0;
const BAR_ROW: f32 = 40.0;
const GAP: f32 = 13.0;

#[derive(Debug, Clone, Default)]
pub struct Drives {
    pub disks: Vec<Disk>,
    /// The health of the disk the system is on.
    pub system: Option<Reading>,
    pub network: Vec<(String, PathBuf)>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Row {
    pub label: String,
    pub glyph: &'static str,
    pub place: Option<Place>,
    /// The disk this row is, with how full it is.
    pub disk: Option<String>,
    pub used: Option<f32>,
    pub eject: bool,
    pub pin: bool,
    /// A line above.
    pub gap: bool,
    /// Part of the running system.
    pub system: bool,
    /// On the Disks page only.
    pub hidden: bool,
    pub locked: bool,
    /// Bytes of a disk that is not open.
    pub size: u64,
    /// Bytes free and in all, read with the rows: a slow disk must not be
    /// asked while the window is drawn.
    pub space: Option<(u64, u64)>,
    /// What the drive says of itself, for the Disks page.
    pub health: Option<Reading>,
}

fn row(label: impl Into<String>, glyph: &'static str, place: Option<Place>) -> Row {
    Row {
        label: label.into(),
        glyph,
        place,
        disk: None,
        used: None,
        eject: false,
        pin: false,
        gap: false,
        system: false,
        hidden: false,
        locked: false,
        size: 0,
        space: None,
        health: None,
    }
}

fn space(path: &std::path::Path) -> Option<(u64, u64)> {
    let s = rustix::fs::statvfs(path).ok()?;
    (s.f_blocks > 0).then(|| (s.f_bavail * s.f_frsize, s.f_blocks * s.f_frsize))
}

fn used((free, all): (u64, u64)) -> f32 {
    1.0 - free as f32 / all as f32
}

pub fn rows(env: &Env, prefs: &Prefs, drives: &Drives) -> Vec<Row> {
    let folder = |l: &str, g, p: PathBuf| row(l, g, Some(Place::Folder(p)));
    let home = &env.home;
    let mut out = vec![folder("Home", "M4 11l8-7 8 7M6 10v10h12V10", home.clone())];
    for (key, name, icon) in [
        ("DOCUMENTS", "Documents", glyph::TEXT),
        ("DOWNLOAD", "Downloads", "M12 4v11M7 11l5 5 5-5M5 20h14"),
        ("MUSIC", "Music", glyph::AUDIO),
        ("PICTURES", "Pictures", glyph::IMAGE),
        ("VIDEOS", "Videos", "M4 6h12v12H4zM16 10l5-3v10l-5-3"),
    ] {
        let dir = user_dir(home, key, name);
        if dir.is_dir() {
            out.push(folder(name, icon, dir));
        }
    }
    for pin in &prefs.pins {
        let name = pin
            .file_name()
            .map_or_else(|| pin.display().to_string(), nexus_fs::name::shown);
        let mut r = folder(&name, glyph::PIN, pin.clone());
        r.pin = true;
        out.push(r);
    }
    out.push(row(
        "Recent",
        "M12 3a9 9 0 1 0 .01 0zM12 7v5l3.500 2",
        Some(Place::Recent),
    ));
    out.push(row("Trash", glyph::TRASH, Some(Place::Trash)));
    let mut computer = row("Disks", glyph::COMPUTER, Some(Place::Computer));
    computer.gap = true;
    out.push(computer);
    let mut system = folder("System", glyph::MONITOR, "/".into());
    system.space = space(std::path::Path::new("/"));
    system.used = system.space.map(used);
    system.system = true;
    system.health = drives.system;
    out.push(system);
    for d in &drives.disks {
        let mut r = row(
            d.name.clone(),
            if d.phone {
                glyph::PHONE
            } else if d.locked {
                glyph::LOCK
            } else {
                "M5 5h14v14H5zM8 16h2"
            },
            d.mounted.clone().map(Place::Folder),
        );
        r.disk = Some(d.id.clone());
        r.space = d.mounted.as_deref().and_then(space);
        r.used = r.space.map(used);
        r.eject = !d.system && (d.mounted.is_some() || (d.removable && !d.locked));
        r.hidden = d.system;
        r.locked = d.locked;
        r.size = d.size;
        r.health = d.health;
        out.push(r);
    }
    for (i, (name, path)) in drives.network.iter().enumerate() {
        let mut r = folder(name, glyph::GLOBE, path.clone());
        r.gap = i == 0;
        r.eject = true;
        r.disk = Some(path.display().to_string());
        out.push(r);
    }
    out
}

/// Where each row lies, from the top of the list.
fn spans(rows: &[Row]) -> impl Iterator<Item = (f32, f32)> {
    rows.iter().scan(8.0, |y, r| {
        // It takes no room, and nothing hits it.
        if r.hidden {
            return Some((*y, 0.0));
        }
        if r.gap {
            *y += GAP;
        }
        let h = if r.used.is_some() { BAR_ROW } else { ROW };
        let at = *y;
        *y += h + 2.0;
        Some((at, h))
    })
}

fn height(rows: &[Row]) -> f32 {
    spans(rows).last().map_or(0.0, |(y, h)| y + h + 8.0)
}

pub fn row_at(rows: &[Row], bounds: Rectangle, p: Point) -> Option<usize> {
    let y = p.y - bounds.y;
    bounds
        .contains(p)
        .then(|| spans(rows).position(|(at, h)| y >= at && y < at + h))?
}

/// For the tests: each row's name and middle.
pub fn points(rows: &[Row], bounds: Rectangle) -> Vec<Value> {
    rows.iter()
        .zip(spans(rows))
        .filter(|(r, _)| !r.hidden)
        .map(|(r, (y, h))| json!([r.label, bounds.x + 50.0, bounds.y + y + h / 2.0]))
        .collect()
}

#[derive(Debug, Clone)]
pub enum SideEvent {
    Bounds(Rectangle),
    Click(usize),
    Middle(usize),
    Menu(usize),
    Eject(usize),
}

#[derive(Default)]
struct State {
    scroll: f32,
    bounds: Option<Rectangle>,
    hover: Option<usize>,
}

pub struct SideBar<'a> {
    pub ui: Ui,
    pub rows: &'a [Row],
    pub selected: Option<usize>,
    pub drop: Option<usize>,
}

impl Widget<Msg, iced::Theme, Renderer> for SideBar<'_> {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<State>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(State::default())
    }

    fn size(&self) -> Size<Length> {
        Size::new(Length::Fill, Length::Fill)
    }

    fn layout(&mut self, _: &mut Tree, _: &Renderer, limits: &layout::Limits) -> layout::Node {
        layout::Node::new(limits.max())
    }

    fn operate(
        &mut self,
        _: &mut Tree,
        layout: Layout<'_>,
        _: &Renderer,
        operation: &mut dyn iced::advanced::widget::Operation,
    ) {
        // A notch of the wheel is another way here than in a list.
        let mut notch = nexus_ui::glide::Notch(Some(40.0));
        operation.custom(None, layout.bounds(), &mut notch);
    }

    fn update(
        &mut self,
        tree: &mut Tree,
        event: &Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        _: &Renderer,
        _: &mut dyn Clipboard,
        shell: &mut Shell<'_, Msg>,
        _: &Rectangle,
    ) {
        let state = tree.state.downcast_mut::<State>();
        let b = layout.bounds();
        let most = (height(self.rows) - b.height).max(0.0);
        state.scroll = state.scroll.min(most);
        // Where drops land is told in terms of the scrolled list.
        let moved = Rectangle {
            y: b.y - state.scroll,
            height: b.height + state.scroll,
            ..b
        };
        if state.bounds != Some(moved) {
            state.bounds = Some(moved);
            shell.publish(Msg::Side(SideEvent::Bounds(moved)));
        }
        let under = |p: Point| row_at(self.rows, moved, p);
        match event {
            Event::Mouse(mouse::Event::WheelScrolled { delta }) if cursor.is_over(b) => {
                let dy = match delta {
                    mouse::ScrollDelta::Lines { y, .. } => y * 40.0,
                    mouse::ScrollDelta::Pixels { y, .. } => *y,
                };
                state.scroll = (state.scroll - dy).clamp(0.0, most);
                shell.capture_event();
                shell.request_redraw();
            }
            Event::Mouse(mouse::Event::CursorMoved { .. }) => {
                let hover = cursor.position_over(b).and_then(under);
                if hover != state.hover {
                    state.hover = hover;
                    shell.request_redraw();
                }
            }
            Event::Mouse(mouse::Event::ButtonPressed(button)) => {
                let Some(p) = cursor.position_over(b) else {
                    return;
                };
                let Some(i) = under(p) else { return };
                let on_eject = self.rows[i].eject && p.x > b.x + b.width - 34.0;
                let event = match button {
                    mouse::Button::Left if on_eject => SideEvent::Eject(i),
                    mouse::Button::Left => SideEvent::Click(i),
                    mouse::Button::Middle => SideEvent::Middle(i),
                    mouse::Button::Right => SideEvent::Menu(i),
                    _ => return,
                };
                shell.publish(Msg::Side(event));
                shell.capture_event();
            }
            Event::Window(window::Event::Unfocused) => state.hover = None,
            _ => {}
        }
    }

    fn draw(
        &self,
        tree: &Tree,
        r: &mut Renderer,
        _: &iced::Theme,
        _: &renderer::Style,
        layout: Layout<'_>,
        _: mouse::Cursor,
        _: &Rectangle,
    ) {
        use iced::advanced::Renderer as _;
        let state = tree.state.downcast_ref::<State>();
        let ui = self.ui;
        let b = layout.bounds();
        r.with_layer(b, |r| {
            for (i, (row, (y, h))) in self.rows.iter().zip(spans(self.rows)).enumerate() {
                let y = b.y + y - state.scroll;
                if row.hidden {
                    continue;
                }
                if row.gap {
                    let line = Rectangle::new(
                        Point::new(b.x + 14.0, y - GAP / 2.0 - 1.0),
                        Size::new(b.width - 28.0, 1.0),
                    );
                    draw::quad(r, line, 0.0, ui.line(), None);
                }
                let at = Rectangle::new(Point::new(b.x + 8.0, y), Size::new(b.width - 16.0, h));
                let chosen = self.selected == Some(i);
                if chosen || state.hover == Some(i) {
                    let fill = if chosen {
                        Color {
                            a: if ui.dark { 0.22 } else { 0.16 },
                            ..ui.accent()
                        }
                    } else {
                        ui.hover()
                    };
                    draw::quad(r, at, 8.0, fill, None);
                }
                if self.drop == Some(i) {
                    draw::quad(r, at, 8.0, Color::TRANSPARENT, Some((2.0, ui.accent())));
                }
                let icon = Rectangle::new(
                    Point::new(at.x + 8.0, at.y + (h - 18.0) / 2.0),
                    Size::new(18.0, 18.0),
                );
                // Home and the user's folders wear their own drawings.
                match row
                    .place
                    .as_ref()
                    .and_then(Place::folder)
                    .map(crate::types::folder)
                {
                    Some(own) if own != shell_core::icons::IconId::Folder && row.disk.is_none() => {
                        draw::icon(r, own, ui.dark, icon, 1.0, b);
                    }
                    _ => draw::symbol(r, row.glyph, icon, ui.ink(), b),
                }
                let right = if row.eject { 28.0 } else { 8.0 };
                let mut label = Rectangle::new(
                    Point::new(at.x + 36.0, at.y),
                    Size::new(at.width - 36.0 - right, h),
                );
                if let Some(used) = row.used {
                    label.height -= 10.0;
                    let track = Rectangle::new(
                        Point::new(label.x, at.y + h - 9.0),
                        Size::new(label.width, 4.0),
                    );
                    draw::quad(r, track, 2.0, ui.line(), None);
                    let full = Rectangle {
                        width: (track.width * used.clamp(0.0, 1.0)).max(4.0),
                        ..track
                    };
                    let color = if used > 0.9 {
                        Color::from_rgb8(0xd9, 0x5d, 0x4f)
                    } else {
                        ui.accent()
                    };
                    draw::quad(r, full, 2.0, color, None);
                }
                draw::line(r, &row.label, label, 13.0, ui.ink(), b);
                if row.eject {
                    let e = Rectangle::new(
                        Point::new(at.x + at.width - 24.0, at.y + (h - 16.0) / 2.0),
                        Size::new(16.0, 16.0),
                    );
                    draw::symbol(r, "M12 6l6 8H6zM6 18h12", e, ui.mute(), b);
                }
            }
        });
    }
}

impl<'a> From<SideBar<'a>> for Element<'a, Msg> {
    fn from(s: SideBar<'a>) -> Self {
        Element::new(s)
    }
}

impl Files {
    /// Read the disks now and whenever they change.
    pub fn watch_drives(&mut self) -> Task<Msg> {
        let (tx, rx) = unbounded::<()>();
        let again = tx.clone();
        disks::watch(move || {
            let _ = again.unbounded_send(());
        });
        // Network mounts come and go as folders of the GVfs mount.
        let shares = std::env::var_os("XDG_RUNTIME_DIR")
            .map(|r| PathBuf::from(r).join("gvfs"))
            .and_then(|dir| {
                let tx = tx.clone();
                nexus_fs::watch::watch(&dir, move |_| {
                    let _ = tx.unbounded_send(());
                })
                .ok()
            });
        self.shares = shares;
        let _ = tx.unbounded_send(());
        Task::run(rx, |()| Msg::DrivesChanged)
    }

    pub fn read_drives(&self) -> Task<Msg> {
        crate::actions::off(
            || {
                let (disks, system) = disks::list();
                Drives {
                    disks,
                    system,
                    network: disks::network(),
                }
            },
            Msg::Drives,
        )
    }

    pub fn side_event(&mut self, event: SideEvent, cx: &mut Cx<Msg>) -> Task<Msg> {
        match event {
            SideEvent::Bounds(b) => self.side_at = b,
            SideEvent::Click(i) => {
                let Some(row) = self.rows.get(i).cloned() else {
                    return Task::none();
                };
                match (row.place, row.disk) {
                    (Some(place), _) => return self.go(place, cx),
                    (None, Some(id)) => return self.mount(id),
                    _ => {}
                }
            }
            SideEvent::Middle(i) => {
                if let Some(place) = self.rows.get(i).and_then(|r| r.place.clone()) {
                    return self.add_tab(place, cx);
                }
            }
            SideEvent::Eject(i) => {
                if let Some(id) = self.rows.get(i).and_then(|r| r.disk.clone()) {
                    return self.eject(id);
                }
            }
            SideEvent::Menu(i) => {
                let Some(row) = self.rows.get(i).cloned() else {
                    return Task::none();
                };
                let mut m = Vec::new();
                if let Some(place) = &row.place {
                    m.push(Item::new("Open", Msg::Go(place.clone())));
                    m.push(Item::new(
                        "Open in new tab",
                        Msg::NewTab(Some(place.clone())),
                    ));
                    if let Some(dir) = place.folder()
                        && row.pin
                    {
                        let dir = dir.to_owned();
                        m.push(Item::new("Move up", Msg::PinMove(dir.clone(), -1)));
                        m.push(Item::new("Move down", Msg::PinMove(dir.clone(), 1)));
                        m.push(Item::new("Unpin", Msg::Unpin(dir)));
                    }
                    if *place == Place::Trash {
                        m.push(Item::new("Empty trash", Msg::EmptyTrash));
                    }
                }
                if let Some(id) = row.disk {
                    if row.place.is_none() {
                        m.push(Item::new("Mount", Msg::Mount(id.clone())));
                    }
                    if row.eject {
                        m.push(Item::new("Eject", Msg::Eject(id)));
                    }
                }
                if !m.is_empty() {
                    cx.menu(m);
                }
            }
        }
        Task::none()
    }

    /// Mount a disk, unlocking it first when it is locked, or a phone.
    pub fn mount(&mut self, id: String) -> Task<Msg> {
        let Some(disk) = self.drive.disks.iter().find(|d| d.id == id) else {
            return Task::none();
        };
        if let Some(at) = &disk.mounted {
            return Task::done(Msg::Go(Place::Folder(at.clone())));
        }
        if disk.locked {
            self.ask_unlock(id);
            return iced::widget::operation::focus(crate::app::INPUT_ID);
        }
        let phone = disk.phone;
        crate::actions::off(
            move || {
                if phone {
                    disks::gio_mount(&id, None).map(|()| None)
                } else {
                    disks::mount(&id).map(Some)
                }
            },
            |r| match r {
                Ok(Some(at)) => Msg::Go(Place::Folder(at)),
                Ok(None) => Msg::DrivesChanged,
                Err(e) => Msg::Toast(e),
            },
        )
    }

    pub fn eject(&mut self, id: String) -> Task<Msg> {
        let network = self
            .drive
            .network
            .iter()
            .any(|n| n.1.as_os_str() == id.as_str());
        let phone = self.drive.disks.iter().any(|d| d.id == id && d.phone);
        // Nothing of ours keeps it busy.
        let gone = self
            .drive
            .disks
            .iter()
            .find(|d| d.id == id)
            .and_then(|d| d.mounted.clone())
            .or_else(|| network.then(|| PathBuf::from(&id)));
        if let Some(root) = gone {
            if self.jobs_touch(&root) {
                return Task::done(Msg::Toast(
                    "Still writing to it. Wait or cancel first".into(),
                ));
            }
            let home = self.env.home.clone();
            for t in &mut self.tabs {
                if t.place.folder().is_some_and(|p| p.starts_with(&root)) {
                    t.place = Place::Folder(home.clone());
                    t.watcher = None;
                    t.all.clear();
                    t.view.clear();
                    t.selected.clear();
                    t.focus = None;
                    self.queued.push(Task::done(Msg::Reload));
                }
            }
        }
        let start = Task::done(Msg::Toast("Ejecting\u{2026} do not pull it out yet".into()));
        let work = crate::actions::off(
            move || {
                if network || phone {
                    disks::gio_unmount(&id)
                } else {
                    disks::eject(&id)
                }
            },
            |r| match r {
                Ok(()) => Msg::Toast("It can be taken out now".into()),
                Err(e) => Msg::Toast(e),
            },
        );
        start.chain(work)
    }

    pub fn connect_server(&mut self) -> Task<Msg> {
        self.sheets.push(crate::actions::Sheet::Input {
            title: "Connect to a server".into(),
            hint: "smb://name/share  or  sftp://name/  or  dav://name/",
            value: String::new(),
            ok: "Connect",
            what: crate::actions::InputFor::Server,
            secret: false,
            template: None,
            paths: Vec::new(),
            job: None,
        });
        iced::widget::operation::focus(crate::app::INPUT_ID)
    }

    pub fn mount_address(&mut self, address: String) -> Task<Msg> {
        self.connect(address, None)
    }

    pub fn connect(&mut self, address: String, password: Option<String>) -> Task<Msg> {
        crate::actions::off(
            move || {
                let done = disks::gio_mount(&address, password.as_deref());
                (address, done)
            },
            |(address, done)| match done {
                Ok(()) => Msg::DrivesChanged,
                Err(e) if e == "password" => Msg::WantPassword(address),
                Err(e) => Msg::Toast(e),
            },
        )
    }
}
