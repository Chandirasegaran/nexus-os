//! Thin iced application state and trait wiring for `nexus-portal-files`.

use crate::actions::{fallback_request, resolve_start_dir};
use crate::fileview::ViewEvent;
use crate::keys::Control;
use crate::kinds;
use crate::model::{Location, PickerModel};
use crate::parent;
use crate::store::{PickerPrefs, PlaceItem, PlaceTarget, ViewMode, places};
use crate::thumbs::{self, Thumbs};
use crate::view;
use crate::worker::{WorkResult, Worker};
use iced::futures::channel::mpsc::{UnboundedReceiver, UnboundedSender, unbounded};
use iced::keyboard::Key;
use iced::widget::operation;
use iced::{Element, Rectangle, Task};
use nexus_app::{App, BarButton, Cx, KeyPress};
use nexus_portal::picker::{Choice, PickerMode, PickerRequest};
use nexus_ui::nav::Ring;
use serde_json::{Value, json};
use std::ffi::OsString;
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};

pub const PATH_ID: &str = "picker-path";
pub const SEARCH_ID: &str = "picker-search";
pub const SAVE_NAME_ID: &str = "picker-save-name";
pub const NEW_FOLDER_ID: &str = "picker-new-folder";
/// No field has this: focusing it takes the keyboard from the fields.
pub const NO_FIELD: &str = "picker-no-field";

static INITIAL_REQUEST: OnceLock<Mutex<Option<PickerRequest>>> = OnceLock::new();

pub fn set_initial_request(req: PickerRequest) {
    let cell = INITIAL_REQUEST.get_or_init(|| Mutex::new(None));
    *cell.lock().unwrap_or_else(|e| e.into_inner()) = Some(req);
}

#[derive(Debug, Clone)]
pub enum Msg {
    Work(WorkResult),
    Thumb(thumbs::Made),
    View(ViewEvent),
    Place(usize),
    Back,
    Forward,
    Up,
    Reload,
    Crumb(PathBuf),
    EditPath,
    PathTyped(String),
    PathSubmit,
    PathCancel,
    SearchTyped(String),
    SearchClear,
    SaveNameTyped(String),
    ToggleView,
    ToggleHidden,
    OpenNewFolder,
    NewFolderTyped(String),
    CreateFolder,
    CancelModal,
    PickFilterMenu,
    SelectFilter(Option<usize>),
    ToggleChoice(usize),
    PickChoiceMenu(usize),
    SelectChoice(usize, String),
    Confirm,
    ConfirmOverwrite,
    Cancel,
    ShowAllFiles,
    GoHome,
    Key(KeyPress),
    ParentAttached,
}

pub struct PickerApp {
    pub request: PickerRequest,
    pub home: PathBuf,
    pub prefs: PickerPrefs,
    pub model: PickerModel,
    pub places: Vec<PlaceItem>,
    pub thumbs: Thumbs,
    pub thumb_tx: Option<UnboundedSender<thumbs::Made>>,
    pub worker: Worker,
    worker_rx: Option<UnboundedReceiver<WorkResult>>,
    pub scroll: f32,
    pub view_bounds: Rectangle,
    pub search_text: String,
    pub path_edit: Option<String>,
    pub save_name: String,
    pub active_filter: Option<usize>,
    pub choices: Vec<Choice>,
    pub new_folder: Option<(String, Option<String>)>,
    pub overwrite: Option<Vec<PathBuf>>,
    /// Where the keyboard is, as a place in [`PickerApp::controls`].
    pub ring: Ring,
    pub answered: bool,
}

impl PickerApp {
    pub fn active_filter_ref(&self) -> Option<&nexus_portal::picker::Filter> {
        self.active_filter.and_then(|i| self.request.filters.get(i))
    }

    pub fn is_dir_mode(&self) -> bool {
        matches!(
            self.request.mode,
            PickerMode::OpenFile {
                directory: true,
                ..
            } | PickerMode::SaveFiles { .. }
        )
    }

    /// Saving, or choosing a folder, in a real folder.
    pub fn makes_folders(&self) -> bool {
        !matches!(
            self.request.mode,
            PickerMode::OpenFile {
                directory: false,
                ..
            }
        ) && self.model.location.folder().is_some()
    }

    pub fn is_multiple(&self) -> bool {
        matches!(
            self.request.mode,
            PickerMode::OpenFile { multiple: true, .. }
        )
    }

    pub fn can_accept(&self) -> bool {
        match &self.request.mode {
            PickerMode::OpenFile {
                directory: true, ..
            }
            | PickerMode::SaveFiles { .. } => {
                self.model.location.folder().is_some()
                    || self.model.chosen().any(|i| i.entry.is_dir())
            }
            PickerMode::OpenFile {
                directory: false, ..
            } => self.model.selected.iter().any(|&i| {
                self.model
                    .item(i)
                    .is_some_and(|x| x.entry.is_dir() || x.selectable)
            }),
            PickerMode::SaveFile { .. } => {
                self.model.location.folder().is_some() && !self.save_name.trim().is_empty()
            }
        }
    }

    /// Filter and sort again after the list or a setting changed.
    pub fn rearrange(&mut self) {
        let dir_mode = self.is_dir_mode();
        let filter = self.active_filter.and_then(|i| self.request.filters.get(i));
        self.model.arrange(filter, dir_mode);
    }

    fn go_place(&mut self, i: usize) {
        if let Some(p) = self.places.get(i).cloned() {
            let loc = match p.target {
                PlaceTarget::Folder(d) => Location::Folder(d),
                PlaceTarget::Recent => Location::Recent,
            };
            self.navigate(loc);
        }
    }

    fn go_history(&mut self, forward: bool) {
        let seq = if forward {
            self.model.forward()
        } else {
            self.model.back()
        };
        if let Some(seq) = seq {
            self.dispatch_load(seq);
        }
    }

    fn toggle_view(&mut self) {
        self.prefs.view = match self.prefs.view {
            ViewMode::List => ViewMode::Grid,
            ViewMode::Grid => ViewMode::List,
        };
        self.prefs.save();
    }

    fn toggle_hidden(&mut self) {
        self.model.hidden = !self.model.hidden;
        self.prefs.hidden = self.model.hidden;
        self.prefs.save();
        self.rearrange();
    }

    /// The name to save under, byte for byte.
    fn save_name_bytes(&self) -> Vec<u8> {
        match &self.model.selected_raw_name {
            Some((shown, raw)) if *shown == self.save_name => raw.as_bytes().to_vec(),
            _ => self.save_name.as_bytes().to_vec(),
        }
    }

    /// Saving as another type changes the name's ending.
    fn retype(&mut self, idx: Option<usize>) {
        if !matches!(self.request.mode, PickerMode::SaveFile { .. }) {
            return;
        }
        let Some(chosen) = idx.and_then(|i| self.request.filters.get(i)) else {
            return;
        };
        let name = self.save_name_bytes();
        if let Some(new) = kinds::renamed(&name, chosen, &self.request.filters) {
            let new = OsString::from_vec(new);
            self.save_name = nexus_fs::name::shown(&new);
            self.model.selected_raw_name = Some((self.save_name.clone(), new));
        }
    }

    fn select_filter(&mut self, idx: Option<usize>) {
        self.retype(idx);
        self.active_filter = idx;
        self.rearrange();
    }

    fn toggle_choice(&mut self, i: usize) {
        if let Some(c) = self.choices.get_mut(i) {
            c.selected = if c.selected == "true" {
                "false"
            } else {
                "true"
            }
            .into();
        }
    }
}

impl App for PickerApp {
    type Message = Msg;

    fn new(_args: &[String], _cx: &mut Cx<Msg>) -> Self {
        let request = INITIAL_REQUEST
            .get()
            .and_then(|m| m.lock().unwrap_or_else(|e| e.into_inner()).take())
            .unwrap_or_else(fallback_request);
        let home = std::env::var_os("HOME").map_or_else(|| PathBuf::from("/"), PathBuf::from);
        let prefs = PickerPrefs::load();
        let start = resolve_start_dir(&request, &home);
        let save_name = match &request.mode {
            PickerMode::SaveFile { current_name } => current_name.clone(),
            _ => String::new(),
        };
        let active_filter = request.current_filter;
        let choices = request.choices.clone();
        let (work_tx, work_rx) = unbounded();
        let worker = Worker::spawn(move |res| work_tx.unbounded_send(res).is_ok());
        let model = PickerModel::new(start, prefs.sort, prefs.descending, prefs.hidden);
        Self {
            request,
            places: places(&home),
            home,
            prefs,
            model,
            thumbs: Thumbs::default(),
            thumb_tx: None,
            worker,
            worker_rx: Some(work_rx),
            scroll: 0.0,
            view_bounds: Rectangle::default(),
            search_text: String::new(),
            path_edit: None,
            save_name,
            active_filter,
            choices,
            new_folder: None,
            overwrite: None,
            ring: Ring::default(),
            answered: false,
        }
    }

    fn opened(&mut self, cx: &mut Cx<Msg>) -> Task<Msg> {
        let mut tasks = Vec::new();
        if let Some(rx) = self.worker_rx.take() {
            tasks.push(Task::run(rx, Msg::Work));
        }
        let (thumb_tx, thumb_rx) = unbounded();
        self.thumb_tx = Some(thumb_tx);
        tasks.push(Task::run(thumb_rx, Msg::Thumb));
        if let Some(handle) = self.request.parent_window.clone() {
            tasks.push(
                iced::window::run(cx.window, move |w| parent::attach(w, &handle))
                    .map(|()| Msg::ParentAttached),
            );
        }
        if matches!(self.request.mode, PickerMode::SaveFile { .. }) {
            tasks.push(self.focus_on(Control::Name));
            tasks.push(operation::select_all(SAVE_NAME_ID));
        } else {
            tasks.push(self.focus_on(Control::List));
        }
        let seq = self.model.generation;
        self.dispatch_load(seq);
        Task::batch(tasks)
    }

    fn update(&mut self, message: Msg, cx: &mut Cx<Msg>) -> Task<Msg> {
        match message {
            Msg::Work(res) => self.handle_work(res),
            Msg::Thumb(made) => self.thumbs.put(made),
            Msg::View(ev) => return self.handle_view_event(ev, cx),
            Msg::Place(i) => self.go_place(i),
            Msg::Back => self.go_history(false),
            Msg::Forward => self.go_history(true),
            Msg::Up => {
                if let Some(seq) = self.model.up() {
                    self.dispatch_load(seq);
                }
            }
            Msg::Reload => {
                let seq = self.model.begin_load();
                self.dispatch_load(seq);
            }
            Msg::Crumb(dir) => self.navigate(Location::Folder(dir)),
            Msg::EditPath => return self.start_path_edit(),
            Msg::PathTyped(s) => self.path_edit = Some(s),
            Msg::PathSubmit => self.submit_path(cx),
            Msg::PathCancel => self.path_edit = None,
            Msg::SearchTyped(s) => self.handle_search(s),
            Msg::SearchClear => self.handle_search(String::new()),
            Msg::SaveNameTyped(s) => {
                self.model.selected_raw_name = None;
                self.save_name = s;
                self.ring.at = self.controls().iter().position(|&c| c == Control::Name);
            }
            Msg::ToggleView => self.toggle_view(),
            Msg::ToggleHidden => self.toggle_hidden(),
            Msg::OpenNewFolder if self.makes_folders() => {
                self.new_folder = Some((String::new(), None));
                return operation::focus(NEW_FOLDER_ID);
            }
            Msg::OpenNewFolder => {}
            Msg::NewFolderTyped(s) => self.new_folder = Some((s, None)),
            Msg::CreateFolder => self.submit_new_folder(cx),
            Msg::CancelModal => self.new_folder = None,
            Msg::PickFilterMenu => self.pick_filter_menu(cx),
            Msg::SelectFilter(idx) => self.select_filter(idx),
            Msg::ToggleChoice(i) => self.toggle_choice(i),
            Msg::PickChoiceMenu(i) => self.pick_choice_menu(i, cx),
            Msg::SelectChoice(i, val) => {
                if let Some(c) = self.choices.get_mut(i) {
                    c.selected = val;
                }
            }
            Msg::Confirm => return self.confirm(cx),
            Msg::ConfirmOverwrite => {
                if let Some(paths) = self.overwrite.take() {
                    return self.finish(paths, cx);
                }
            }
            Msg::Cancel => cx.close(),
            Msg::ShowAllFiles => self.select_filter(None),
            Msg::GoHome => self.navigate(Location::Folder(self.home.clone())),
            Msg::Key(press) => return self.handle_key(press, cx),
            Msg::ParentAttached => {}
        }
        Task::none()
    }

    fn view<'a>(&'a self, cx: &'a Cx<Msg>) -> Element<'a, Msg> {
        view::main_view(self, cx)
    }

    fn title(&self) -> Option<String> {
        Some(self.request.title.clone())
    }

    fn buttons(&self) -> Vec<BarButton<Msg>> {
        view::title_buttons(self)
    }

    fn key(&self, press: &KeyPress) -> Option<Msg> {
        Some(Msg::Key(press.clone()))
    }

    fn claims(&self, press: &KeyPress) -> bool {
        press.modifiers.control()
            && matches!(&press.key, Key::Character(c) if c.eq_ignore_ascii_case("n"))
    }

    fn modal<'a>(&'a self, cx: &'a Cx<Msg>) -> Option<(Element<'a, Msg>, Msg)> {
        let (name, err) = self.new_folder.as_ref()?;
        Some(view::new_folder_modal(cx.ui, name, err.as_deref()))
    }

    fn debug(&self) -> Value {
        let names: Vec<String> = (0..self.model.len())
            .filter_map(|i| self.model.item(i).map(|x| x.display_name.clone()))
            .collect();
        let selected: Vec<String> = self
            .model
            .chosen()
            .map(|i| i.display_name.clone())
            .collect();
        json!({
            "title": self.request.title,
            "dir": self.model.location.folder().map(|p| p.to_string_lossy().into_owned()),
            "names": names,
            "selected": selected,
            "view_mode": format!("{:?}", self.prefs.view),
            "pictured": (0..self.model.len())
                .filter_map(|i| self.model.item(i))
                .filter(|i| self.thumbs.get(&i.path, i.entry.mtime).is_some())
                .map(|i| i.display_name.clone())
                .collect::<Vec<_>>(),
            "hidden": self.model.hidden,
            "filter": self.active_filter,
            "save_name": self.save_name,
            "focus": format!("{:?}", self.control()),
            "search": self.search_text,
            "loading": self.model.loading,
            "choices": self.choices.iter().map(|c| (&c.id, &c.selected)).collect::<Vec<_>>(),
        })
    }
}
