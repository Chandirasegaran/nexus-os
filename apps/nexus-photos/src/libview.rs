//! The library's window: the grid, the albums and their sheets.

use crate::library::{self, Album, CELL, GAP, Item, Row, Store};
use crate::loader::beside;
use crate::{Msg, Photos, Screen, actions, folder, thumbs};
use iced::futures::channel::mpsc::UnboundedSender;
use iced::keyboard::{Key, key::Named};
use iced::widget::{Id, Space, column, container, image, mouse_area, operation, row, sensor, text};
use iced::{Alignment, ContentFit, Element, Length, Task};
use nexus_app::{Cx, Item as MenuItem, KeyPress, Kind};
use nexus_ui::{Ui, glyph};
use std::path::{Path, PathBuf};

const SCROLL: &str = "nexus-photos-grid";
const SEARCH: &str = "nexus-photos-search";
const NAME: &str = "nexus-photos-album";
pub const TOOLS: f32 = 52.0;

pub const SECTIONS: [&str; 3] = ["Pictures", "Favourites", "Albums"];

#[derive(Debug, Clone)]
pub enum Sheet {
    /// The name being typed, and a picture to put in it.
    NewAlbum(String, Option<PathBuf>),
    /// The folder looked into, and the folders in it.
    Folders(PathBuf, Vec<PathBuf>),
}

#[derive(Default)]
pub struct Library {
    pub store: Store,
    pub items: Vec<Item>,
    /// Indexes into `items` of what the grid shows.
    pub shown: Vec<usize>,
    pub rows: Vec<Row>,
    pub section: usize,
    pub album: Option<usize>,
    pub query: String,
    pub scroll: f32,
    pub height: f32,
    pub width: f32,
    pub focus: Option<usize>,
    pub scanning: bool,
    pub thumbs: thumbs::Thumbs,
    pub wants: Option<UnboundedSender<thumbs::Made>>,
    pub sheet: Option<Sheet>,
}

#[derive(Debug, Clone)]
pub enum LibMsg {
    Show,
    Section(usize),
    Scanned(Vec<Item>),
    Thumb(thumbs::Made),
    Scrolled(f32, f32),
    Query(String),
    Open(usize),
    Menu(usize),
    Favourite(PathBuf),
    AlbumPicker(PathBuf),
    AddTo(usize, PathBuf),
    RemoveFrom(usize, PathBuf),
    NewAlbum(Option<PathBuf>),
    AlbumName(String),
    Create,
    OpenAlbum(usize),
    DeleteAlbum(usize),
    AddFolder,
    Browse(PathBuf),
    Choose,
    ForgetFolder(PathBuf),
    Folders,
    CloseSheet,
    Resized(f32, f32),
}

fn folders_in(dir: &Path) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| !folder::name(p).starts_with('.') && p.is_dir())
        .take(500)
        .collect();
    out.sort_by(|a, b| folder::natural(&folder::name(a), &folder::name(b)));
    out
}

fn columns(width: f32) -> usize {
    (((width - 2.0 * GAP + GAP) / (CELL + GAP)) as usize).max(1)
}

impl Photos {
    pub fn save_store(&mut self, cx: &mut Cx<Msg>) {
        if let Err(e) = self.lib.store.save(&actions::data_dir()) {
            cx.toast(format!("Could not save: {e}"));
        }
    }

    pub fn scan(&mut self) -> Task<Msg> {
        self.lib.scanning = true;
        let mut roots = vec![library::pictures_dir()];
        roots.extend(self.lib.store.folders.iter().cloned());
        beside(move || library::scan(&roots))
            .map(|items| Msg::Lib(LibMsg::Scanned(items.unwrap_or_default())))
    }

    /// Choose what the grid shows and lay it out.
    pub fn arrange(&mut self) {
        let l = &mut self.lib;
        let only: Option<&[PathBuf]> = match (l.section, l.album) {
            (1, _) => Some(&l.store.favourites),
            (2, Some(a)) => l.store.albums.get(a).map(|a| a.pictures.as_slice()),
            _ => None,
        };
        let only: Option<std::collections::HashSet<&PathBuf>> = only.map(|o| o.iter().collect());
        l.shown = (0..l.items.len())
            .filter(|&i| {
                let item = &l.items[i];
                only.as_ref().is_none_or(|o| o.contains(&item.path))
                    && library::matches(item, &l.query)
            })
            .collect();
        l.rows = library::rows(l.shown.iter().map(|&i| &l.items[i].date), columns(l.width));
        l.focus = l.focus.filter(|&f| f < l.shown.len());
        self.want();
    }

    /// Ask for the thumbnails now on screen.
    fn want(&mut self) {
        let l = &mut self.lib;
        let Some(wants) = l.wants.clone() else {
            return;
        };
        let (seen, ..) = library::visible(&l.rows, l.scroll, l.height);
        // The last asked is made first: ask from the bottom up.
        for row in l.rows[seen].iter().rev() {
            if let Row::Tiles(range) = row {
                for &i in l.shown[range.clone()].iter().rev() {
                    let item = &l.items[i];
                    l.thumbs.want(&item.path, item.mtime, &wants);
                }
            }
        }
    }

    fn scroll_to_focus(&mut self) -> Task<Msg> {
        let l = &mut self.lib;
        let Some(f) = l.focus else {
            return Task::none();
        };
        let mut y = 0.0;
        for r in &l.rows {
            if matches!(r, Row::Tiles(t) if t.contains(&f)) {
                break;
            }
            y += r.height();
        }
        let to = l.scroll.clamp((y + CELL + GAP - l.height).max(0.0), y);
        if to == l.scroll {
            return Task::none();
        }
        l.scroll = to;
        self.want();
        operation::scroll_to(Id::new(SCROLL), operation::AbsoluteOffset { x: 0.0, y: to })
    }

    fn open_tile(&mut self, at: usize, cx: &mut Cx<Msg>) -> Task<Msg> {
        let list: Vec<PathBuf> = self
            .lib
            .shown
            .iter()
            .map(|&i| self.lib.items[i].path.clone())
            .collect();
        let Some(file) = list.get(at).cloned() else {
            return Task::none();
        };
        self.lib.focus = Some(at);
        self.screen = Screen::View;
        self.from_library = true;
        self.open_in(list, &file, cx)
    }

    pub fn lib_update(&mut self, msg: LibMsg, cx: &mut Cx<Msg>) -> Task<Msg> {
        match msg {
            LibMsg::Show => {
                self.screen = Screen::Library;
                self.show = false;
                let full = if self.full {
                    self.set_full(false, cx)
                } else {
                    Task::none()
                };
                self.arrange();
                let back = operation::scroll_to(
                    Id::new(SCROLL),
                    operation::AbsoluteOffset {
                        x: 0.0,
                        y: self.lib.scroll,
                    },
                );
                return Task::batch([full, self.scan(), back]);
            }
            LibMsg::Section(s) => {
                self.lib.section = s;
                self.lib.album = None;
                self.lib.focus = None;
                self.lib.scroll = 0.0;
                self.arrange();
                return operation::scroll_to(
                    Id::new(SCROLL),
                    operation::AbsoluteOffset { x: 0.0, y: 0.0 },
                );
            }
            LibMsg::Scanned(items) => {
                self.lib.scanning = false;
                self.lib.items = items;
                self.arrange();
            }
            LibMsg::Thumb(made) => self.lib.thumbs.put(made),
            LibMsg::Scrolled(y, height) => {
                self.lib.scroll = y;
                self.lib.height = height;
                self.want();
            }
            LibMsg::Query(q) => {
                self.lib.query = q;
                self.lib.scroll = 0.0;
                self.arrange();
                return operation::scroll_to(
                    Id::new(SCROLL),
                    operation::AbsoluteOffset { x: 0.0, y: 0.0 },
                );
            }
            LibMsg::Open(at) => return self.open_tile(at, cx),
            LibMsg::Menu(at) => {
                let Some(path) = self
                    .lib
                    .shown
                    .get(at)
                    .map(|&i| self.lib.items[i].path.clone())
                else {
                    return Task::none();
                };
                self.lib.focus = Some(at);
                let favourite = self.lib.store.is_favourite(&path);
                let lib = |m| Msg::Lib(m);
                let mut items = vec![
                    MenuItem::new("Open", lib(LibMsg::Open(at))),
                    MenuItem::new("Favourite", lib(LibMsg::Favourite(path.clone())))
                        .checked(favourite),
                    MenuItem::new("Add to album…", lib(LibMsg::AlbumPicker(path.clone()))),
                ];
                if let (2, Some(a)) = (self.lib.section, self.lib.album) {
                    items.push(MenuItem::new(
                        "Take out of this album",
                        lib(LibMsg::RemoveFrom(a, path)),
                    ));
                }
                cx.menu(items);
            }
            LibMsg::Favourite(path) => {
                self.lib.store.favourite(&path);
                self.save_store(cx);
                if self.screen == Screen::Library {
                    self.arrange();
                }
            }
            LibMsg::AlbumPicker(path) => {
                let mut items: Vec<_> = self
                    .lib
                    .store
                    .albums
                    .iter()
                    .enumerate()
                    .map(|(i, a)| {
                        MenuItem::new(a.name.clone(), Msg::Lib(LibMsg::AddTo(i, path.clone())))
                            .checked(a.pictures.contains(&path))
                    })
                    .collect();
                items.push(MenuItem::new(
                    "New album…",
                    Msg::Lib(LibMsg::NewAlbum(Some(path))),
                ));
                cx.menu(items);
            }
            LibMsg::AddTo(i, path) => {
                if let Some(a) = self.lib.store.albums.get_mut(i) {
                    if !a.pictures.contains(&path) {
                        a.pictures.push(path);
                    }
                    let words = format!("Added to {}", a.name);
                    self.save_store(cx);
                    cx.toast(words);
                }
            }
            LibMsg::RemoveFrom(i, path) => {
                if let Some(a) = self.lib.store.albums.get_mut(i) {
                    a.pictures.retain(|p| p != &path);
                    self.save_store(cx);
                    self.arrange();
                }
            }
            LibMsg::NewAlbum(with) => {
                self.lib.sheet = Some(Sheet::NewAlbum(String::new(), with));
                return operation::focus(NAME);
            }
            LibMsg::AlbumName(n) => {
                if let Some(Sheet::NewAlbum(name, _)) = &mut self.lib.sheet {
                    *name = n.chars().take(60).collect();
                }
            }
            LibMsg::Create => {
                if let Some(Sheet::NewAlbum(name, with)) = &self.lib.sheet {
                    let name = name.trim().to_owned();
                    if name.is_empty() {
                        return Task::none();
                    }
                    let pictures = with.iter().cloned().collect();
                    self.lib.store.albums.push(Album { name, pictures });
                    self.lib.sheet = None;
                    self.save_store(cx);
                }
            }
            LibMsg::OpenAlbum(i) => {
                self.lib.album = Some(i);
                self.lib.scroll = 0.0;
                self.arrange();
            }
            LibMsg::DeleteAlbum(i) => {
                if i < self.lib.store.albums.len() {
                    self.lib.store.albums.remove(i);
                    self.lib.album = None;
                    self.save_store(cx);
                    self.arrange();
                    cx.toast("Album removed. The pictures stay.");
                }
            }
            LibMsg::AddFolder => {
                let home = PathBuf::from(std::env::var_os("HOME").unwrap_or_else(|| "/".into()));
                let inside = folders_in(&home);
                self.lib.sheet = Some(Sheet::Folders(home, inside));
            }
            LibMsg::Browse(dir) => {
                let inside = folders_in(&dir);
                self.lib.sheet = Some(Sheet::Folders(dir, inside));
            }
            LibMsg::Choose => {
                if let Some(Sheet::Folders(dir, _)) = self.lib.sheet.take()
                    && !self.lib.store.folders.contains(&dir)
                {
                    self.lib.store.folders.push(dir);
                    self.save_store(cx);
                    return self.scan();
                }
            }
            LibMsg::ForgetFolder(dir) => {
                self.lib.store.folders.retain(|f| f != &dir);
                self.save_store(cx);
                return self.scan();
            }
            LibMsg::Folders => {
                let items = self
                    .lib
                    .store
                    .folders
                    .iter()
                    .map(|f| {
                        MenuItem::new(
                            format!("Stop showing {}", folder::name(f)),
                            Msg::Lib(LibMsg::ForgetFolder(f.clone())),
                        )
                    })
                    .chain([MenuItem::new("Add a folder…", Msg::Lib(LibMsg::AddFolder))])
                    .collect();
                cx.menu(items);
            }
            LibMsg::CloseSheet => self.lib.sheet = None,
            LibMsg::Resized(w, h) => {
                if (self.lib.width, self.lib.height) != (w, h) {
                    self.lib.width = w;
                    self.lib.height = h;
                    self.arrange();
                }
            }
        }
        Task::none()
    }

    pub fn lib_key(&mut self, k: KeyPress, cx: &mut Cx<Msg>) -> Task<Msg> {
        let named = match k.key {
            Key::Named(n) => Some(n),
            _ => None,
        };
        if self.lib.sheet.is_some() {
            return Task::none();
        }
        if k.modifiers.control() {
            let c = match &k.key {
                Key::Character(c) => c.as_str(),
                _ => "",
            };
            return match c {
                "1" => self.lib_update(LibMsg::Section(0), cx),
                "2" => self.lib_update(LibMsg::Section(1), cx),
                "3" => self.lib_update(LibMsg::Section(2), cx),
                "f" => operation::focus(SEARCH),
                _ => Task::none(),
            };
        }
        let n = self.lib.shown.len();
        let per = columns(self.lib.width);
        let at = self.lib.focus;
        let to = |step: isize| {
            at.map_or(0, |a| {
                a.saturating_add_signed(step).min(n.saturating_sub(1))
            })
        };
        let move_to = match named {
            Some(Named::ArrowRight) if !k.captured => Some(to(1)),
            Some(Named::ArrowLeft) if !k.captured => Some(to(-1)),
            Some(Named::ArrowDown) => Some(to(per as isize)),
            Some(Named::ArrowUp) => Some(to(-(per as isize))),
            Some(Named::Home) if !k.captured => Some(0),
            Some(Named::End) if !k.captured => Some(n.saturating_sub(1)),
            Some(Named::Enter) if !k.captured => {
                return self.open_tile(at.unwrap_or(0), cx);
            }
            Some(Named::Space) if !k.captured => {
                return match at {
                    Some(a) => self.lib_update(LibMsg::Menu(a), cx),
                    None => Task::none(),
                };
            }
            Some(Named::Escape) => {
                if !self.lib.query.is_empty() {
                    return self.lib_update(LibMsg::Query(String::new()), cx);
                }
                if self.lib.album.is_some() {
                    return self.lib_update(LibMsg::Section(2), cx);
                }
                None
            }
            _ => None,
        };
        if let Some(to) = move_to
            && n > 0
        {
            self.lib.focus = Some(to);
            return self.scroll_to_focus();
        }
        Task::none()
    }

    fn tile<'a>(&'a self, ui: Ui, at: usize) -> Element<'a, Msg> {
        let item = &self.lib.items[self.lib.shown[at]];
        let inside: Element<'a, Msg> = match self.lib.thumbs.get(&item.path, item.mtime) {
            Some((handle, _)) => image(handle.clone())
                .content_fit(ContentFit::Contain)
                .width(Length::Fill)
                .height(Length::Fill)
                .into(),
            None => container(
                text(folder::name(&item.path))
                    .size(11)
                    .color(ui.mute())
                    .wrapping(text::Wrapping::Glyph),
            )
            .center(Length::Fill)
            .into(),
        };
        let focused = self.lib.focus == Some(at);
        let accent = ui.accent();
        let fill = ui.panel_fill();
        let card = container(inside)
            .padding(4)
            .width(CELL)
            .height(CELL)
            .clip(true)
            .style(move |_| container::Style {
                background: Some(fill.into()),
                border: iced::Border {
                    color: accent,
                    width: if focused { 3.0 } else { 0.0 },
                    radius: 8.0.into(),
                },
                ..container::Style::default()
            });
        mouse_area(card)
            .on_press(Msg::Lib(LibMsg::Open(at)))
            .on_right_press(Msg::Lib(LibMsg::Menu(at)))
            .interaction(iced::mouse::Interaction::Pointer)
            .into()
    }

    fn grid<'a>(&'a self, ui: Ui) -> Element<'a, Msg> {
        let l = &self.lib;
        let (seen, above, below) = library::visible(&l.rows, l.scroll, l.height);
        let mut list = column![Space::new().height(above)];
        for r in &l.rows[seen] {
            list = list.push(match r {
                Row::Month(m) => Element::from(
                    container(ui.heading(m.clone()).size(15))
                        .height(r.height())
                        .align_y(Alignment::End)
                        .padding([8, 0]),
                ),
                Row::Tiles(range) => {
                    let mut line = row![].spacing(GAP);
                    for at in range.clone() {
                        line = line.push(self.tile(ui, at));
                    }
                    container(line).height(r.height()).into()
                }
            });
        }
        list = list.push(Space::new().height(below));
        ui.scroll(container(list).padding([0.0, GAP]).width(Length::Fill))
            .id(Id::new(SCROLL))
            .height(Length::Fill)
            .on_scroll(|v| Msg::Lib(LibMsg::Scrolled(v.absolute_offset().y, v.bounds().height)))
            .into()
    }

    fn albums<'a>(&'a self, ui: Ui) -> Element<'a, Msg> {
        let mut list = column![].spacing(4);
        for (i, a) in self.lib.store.albums.iter().enumerate() {
            let line = row![
                ui.text(a.name.clone()).width(Length::Fill),
                ui.muted(format!("{} pictures", a.pictures.len())).size(12),
            ]
            .align_y(Alignment::Center);
            list = list.push(
                ui.row_button(line, Some(Msg::Lib(LibMsg::OpenAlbum(i))), false, false)
                    .height(40),
            );
        }
        if self.lib.store.albums.is_empty() {
            list = list.push(
                ui.muted("No albums yet. Make one with “New album”.")
                    .size(13),
            );
        }
        ui.scroll(list.padding(12)).height(Length::Fill).into()
    }

    pub fn library_page<'a>(&'a self, cx: &'a Cx<Msg>) -> Element<'a, Msg> {
        let ui = cx.ui;
        let l = &self.lib;
        let mut tools = row![].spacing(8).align_y(Alignment::Center);
        if let Some(a) = l.album.and_then(|a| l.store.albums.get(a).map(|x| (a, x))) {
            tools = tools.push(crate::view::tool(
                ui,
                glyph::CHEVRON_LEFT,
                "All albums",
                false,
                Msg::Lib(LibMsg::Section(2)),
            ));
            tools = tools.push(ui.heading(a.1.name.clone()).size(15));
            tools = tools.push(crate::view::tool(
                ui,
                glyph::TRASH,
                "Remove the album",
                false,
                Msg::Lib(LibMsg::DeleteAlbum(a.0)),
            ));
        }
        tools = tools.push(
            nexus_app::search(ui, SEARCH, "Search by name or date", &l.query, |q| {
                Msg::Lib(LibMsg::Query(q))
            })
            .size(13)
            .padding([7, 14])
            .width(Length::Fill),
        );
        if l.section == 2 && l.album.is_none() {
            tools = tools.push(ui.button(
                "New album",
                Kind::Solid,
                Some(Msg::Lib(LibMsg::NewAlbum(None))),
                false,
            ));
        } else {
            tools = tools.push(ui.button(
                "Folders",
                Kind::Plain,
                Some(Msg::Lib(LibMsg::Folders)),
                false,
            ));
        }
        let tools = container(tools)
            .height(TOOLS)
            .center_y(TOOLS)
            .padding([0, 8]);
        let body: Element<'a, Msg> = if l.section == 2 && l.album.is_none() {
            self.albums(ui)
        } else if l.shown.is_empty() {
            let words = if l.scanning && l.items.is_empty() {
                "Looking for pictures…"
            } else if !l.query.is_empty() {
                "Nothing has that name or date."
            } else if l.section == 1 {
                "No favourites yet."
            } else if l.album.is_some() {
                "This album is empty. Right-click a picture to add it."
            } else {
                "No pictures in your Pictures folder yet."
            };
            container(ui.muted(words)).center(Length::Fill).into()
        } else {
            self.grid(ui)
        };
        let body = sensor(container(body).width(Length::Fill).height(Length::Fill))
            .on_show(|s| Msg::Lib(LibMsg::Resized(s.width, s.height)))
            .on_resize(|s| Msg::Lib(LibMsg::Resized(s.width, s.height)));
        column![tools, body].into()
    }

    pub fn sheet<'a>(&'a self, ui: Ui) -> Option<Element<'a, Msg>> {
        let card = match self.lib.sheet.as_ref()? {
            Sheet::NewAlbum(name, _) => column![
                ui.heading("New album"),
                ui.text_field("Name", name)
                    .id(Id::new(NAME))
                    .on_input(|n| Msg::Lib(LibMsg::AlbumName(n)))
                    .on_submit(Msg::Lib(LibMsg::Create)),
                row![
                    Space::new().width(Length::Fill),
                    ui.button(
                        "Cancel",
                        Kind::Plain,
                        Some(Msg::Lib(LibMsg::CloseSheet)),
                        false
                    ),
                    ui.button(
                        "Make album",
                        Kind::Solid,
                        Some(Msg::Lib(LibMsg::Create)),
                        false
                    ),
                ]
                .spacing(8),
            ],
            Sheet::Folders(dir, inside) => {
                let mut list = column![].spacing(2);
                if let Some(up) = dir.parent() {
                    list = list.push(
                        ui.row_button(
                            ui.muted("Up one folder").size(13),
                            Some(Msg::Lib(LibMsg::Browse(up.to_owned()))),
                            false,
                            false,
                        )
                        .height(30),
                    );
                }
                for f in inside {
                    list = list.push(
                        ui.row_button(
                            ui.text(folder::name(f)).size(13),
                            Some(Msg::Lib(LibMsg::Browse(f.clone()))),
                            false,
                            false,
                        )
                        .height(30),
                    );
                }
                column![
                    ui.heading("Add a folder"),
                    ui.muted(dir.to_string_lossy().into_owned()).size(12),
                    container(ui.scroll(list)).height(240),
                    row![
                        Space::new().width(Length::Fill),
                        ui.button(
                            "Cancel",
                            Kind::Plain,
                            Some(Msg::Lib(LibMsg::CloseSheet)),
                            false
                        ),
                        ui.button(
                            "Add this folder",
                            Kind::Solid,
                            Some(Msg::Lib(LibMsg::Choose)),
                            false
                        ),
                    ]
                    .spacing(8),
                ]
            }
        };
        Some(
            ui.panel(card.spacing(12).padding(18), 16.0)
                .width(380)
                .into(),
        )
    }
}
