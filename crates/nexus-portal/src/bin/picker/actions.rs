//! Navigation, confirmation, overwrite prompt, path editing and folder creation
//! actions for `nexus-portal-files`.

use crate::app::{Msg, PATH_ID, PickerApp};
use crate::error::PickerError;
use crate::fileview::{self, ViewEvent};
use crate::keys::Control;
use crate::kinds;
use crate::model::{ConfirmOutcome, Location};
use crate::store::{ViewMode, load_last_folder, save_last_folder};
use crate::worker::{WorkCmd, WorkResult, create_folder};
use iced::Task;
use iced::widget::operation;
use nexus_app::{Cx, Dialog, Item};
use nexus_portal::picker::{
    PickerAnswer, PickerMode, PickerRequest, bytes_from_path, path_from_bytes,
};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

impl PickerApp {
    pub fn dispatch_load(&mut self, seq: u64) {
        self.scroll = 0.0;
        let cmd = match &self.model.location {
            Location::Folder(dir) => WorkCmd::List {
                seq,
                dir: dir.clone(),
            },
            Location::Recent => WorkCmd::Recent {
                seq,
                keep_recent: nexus_config::load().settings.privacy.keep_recent,
            },
            Location::Search { base, query } => WorkCmd::Search {
                seq,
                base: base.clone(),
                query: query.clone(),
                hidden: self.model.hidden,
                stop: Arc::new(AtomicBool::new(false)),
            },
        };
        self.worker.send(cmd);
    }

    pub fn navigate(&mut self, loc: Location) {
        self.path_edit = None;
        self.search_text.clear();
        if let Some(seq) = self.model.go(loc) {
            self.dispatch_load(seq);
        }
    }

    pub fn finish(&mut self, paths: Vec<PathBuf>, cx: &mut Cx<Msg>) -> Task<Msg> {
        if self.answered {
            return Task::none();
        }
        self.answered = true;
        if let Some(first) = paths.first() {
            let folder = if first.is_dir() && self.is_dir_mode() {
                first.as_path()
            } else {
                first.parent().unwrap_or(first.as_path())
            };
            save_last_folder(&self.request.app_key, folder);
        }
        let ans = PickerAnswer {
            paths: paths.iter().map(|p| bytes_from_path(p)).collect(),
            current_filter: self.active_filter_ref().cloned(),
            choices: self
                .choices
                .iter()
                .map(|c| (c.id.clone(), c.selected.clone()))
                .collect(),
        };
        if let Ok(line) = serde_json::to_string(&ans) {
            let mut out = std::io::stdout();
            // Stdout closes immediately after as the picker exits.
            let _ = writeln!(out, "{line}");
            let _ = out.flush();
        }
        cx.close();
        Task::none()
    }

    pub fn confirm(&mut self, cx: &mut Cx<Msg>) -> Task<Msg> {
        let kind = self.active_filter.and_then(|i| self.request.filters.get(i));
        match self
            .model
            .resolve_confirm(&self.request, &self.save_name, kind)
        {
            ConfirmOutcome::Navigate(dir) => {
                self.navigate(Location::Folder(dir));
                Task::none()
            }
            ConfirmOutcome::Accept(paths) => self.finish(paths, cx),
            ConfirmOutcome::AskOverwrite(paths) => {
                self.ask_overwrite(paths, cx);
                Task::none()
            }
            ConfirmOutcome::Error(err) => {
                cx.toast(err.to_string());
                Task::none()
            }
        }
    }

    fn ask_overwrite(&mut self, paths: Vec<PathBuf>, cx: &mut Cx<Msg>) {
        let title = if paths.len() == 1 {
            "Replace existing file?"
        } else {
            "Replace existing files?"
        };
        let body = if paths.len() == 1 {
            let name = paths[0]
                .file_name()
                .map_or_else(String::new, nexus_fs::name::shown);
            format!("\"{name}\" already exists. Replacing it will overwrite its contents.")
        } else {
            let existing = paths
                .iter()
                .filter(|p| p.symlink_metadata().is_ok())
                .count();
            format!("{existing} files already exist in this folder. Replace them?")
        };
        self.overwrite = Some(paths);
        cx.dialog(Dialog {
            title: title.into(),
            body,
            // The last button has the keyboard: Enter again must not replace.
            actions: vec![("Replace", Some(Msg::ConfirmOverwrite)), ("Cancel", None)],
        });
    }

    pub fn want_thumbs(&mut self) {
        let Some(tx) = &self.thumb_tx else {
            return;
        };
        for idx in 0..self.model.len() {
            if let Some(item) = self.model.item(idx)
                && !item.entry.is_dir()
                && crate::thumbs::can(&item.entry.name.to_string_lossy())
                // Not from a network place: it may be slow.
                && !item.path.components().any(|c| c.as_os_str() == "gvfs")
            {
                self.thumbs.want(&item.path, item.entry.mtime, tx);
            }
        }
    }

    pub fn show_focused(&mut self) {
        let Some(i) = self.model.focus else {
            return;
        };
        let rect = fileview::item_rect(self.prefs.view, self.view_bounds.width, i);
        let head = if self.prefs.view == ViewMode::List {
            32.0
        } else {
            0.0
        };
        let h = (self.view_bounds.height - head).max(40.0);
        if rect.y < self.scroll {
            self.scroll = (rect.y - 8.0).max(0.0);
        } else if rect.y + rect.height > self.scroll + h {
            self.scroll = rect.y + rect.height - h + 8.0;
        }
    }

    pub fn sync_save_name_from_selection(&mut self) {
        if !matches!(self.request.mode, PickerMode::SaveFile { .. }) {
            return;
        }
        if let Some(idx) = self.model.focus
            && let Some(item) = self.model.item(idx)
            && !item.entry.is_dir()
        {
            self.save_name.clone_from(&item.display_name);
            self.model.selected_raw_name =
                Some((item.display_name.clone(), item.entry.name.clone()));
        }
    }

    pub fn handle_view_event(&mut self, event: ViewEvent, cx: &mut Cx<Msg>) -> Task<Msg> {
        let dir_mode = self.is_dir_mode();
        let multiple = self.is_multiple();
        match event {
            ViewEvent::Bounds(b) => self.view_bounds = b,
            ViewEvent::Scroll(s) => self.scroll = s,
            ViewEvent::Press { item, ctrl, shift } => {
                let leave = self.focus_on(Control::List);
                match item {
                    Some(i) => {
                        self.model.choose(i, ctrl, shift, multiple, dir_mode);
                        self.sync_save_name_from_selection();
                    }
                    None => self.model.selected.clear(),
                }
                return leave;
            }
            ViewEvent::Activate(i) => {
                let Some(item) = self.model.item(i).cloned() else {
                    return Task::none();
                };
                if item.entry.is_dir() {
                    self.navigate(Location::Folder(item.path));
                } else if !dir_mode {
                    self.model.select_only(i, dir_mode);
                    self.sync_save_name_from_selection();
                    return self.confirm(cx);
                }
            }
            ViewEvent::SortBy(sort) => {
                if self.model.sort == sort {
                    self.model.descending = !self.model.descending;
                } else {
                    self.model.sort = sort;
                    self.model.descending = false;
                }
                self.prefs.sort = self.model.sort;
                self.prefs.descending = self.model.descending;
                self.prefs.save();
                self.rearrange();
            }
        }
        Task::none()
    }

    pub fn handle_work(&mut self, result: WorkResult) {
        match result {
            WorkResult::Batch { seq, items } if seq == self.model.generation => {
                self.model.all.extend(items);
                self.rearrange();
                self.want_thumbs();
            }
            WorkResult::Done { seq } if seq == self.model.generation => {
                self.model.loading = false;
                self.rearrange();
                self.want_thumbs();
            }
            WorkResult::Failed { seq, error } if seq == self.model.generation => {
                self.model.loading = false;
                self.model.error = Some(error);
            }
            WorkResult::Batch { .. } | WorkResult::Done { .. } | WorkResult::Failed { .. } => {}
        }
    }

    pub fn handle_search(&mut self, query: String) {
        self.search_text.clone_from(&query);
        let base = match &self.model.location {
            Location::Folder(d) => d.clone(),
            Location::Search { base, .. } => base.clone(),
            Location::Recent => self.home.clone(),
        };
        if query.trim().is_empty() {
            if matches!(self.model.location, Location::Search { .. }) {
                self.model.back.pop();
                self.model.location = Location::Folder(base);
                let seq = self.model.begin_load();
                self.dispatch_load(seq);
            }
            return;
        }
        if !matches!(self.model.location, Location::Search { .. }) {
            self.model.back.push(self.model.location.clone());
            self.model.forward.clear();
        }
        self.model.location = Location::Search { base, query };
        let seq = self.model.begin_load();
        self.dispatch_load(seq);
    }

    pub fn submit_path(&mut self, cx: &mut Cx<Msg>) {
        let Some(typed) = self.path_edit.take() else {
            return;
        };
        let raw = typed.trim();
        let target = if raw == "~" {
            self.home.clone()
        } else if let Some(rest) = raw.strip_prefix("~/") {
            self.home.join(rest)
        } else {
            PathBuf::from(raw)
        };
        if target.is_dir() {
            self.navigate(Location::Folder(target));
        } else {
            cx.toast(PickerError::NotAFolder(raw.to_owned()).to_string());
        }
    }

    pub fn submit_new_folder(&mut self, cx: &mut Cx<Msg>) {
        let Some((name, _)) = self.new_folder.clone() else {
            return;
        };
        let Some(parent) = self.model.location.folder().map(PathBuf::from) else {
            self.new_folder = Some((name, Some("Open a folder first.".into())));
            return;
        };
        match create_folder(&parent, &name) {
            Ok(created) => {
                self.new_folder = None;
                self.model.wanted_name = created.file_name().map(ToOwned::to_owned);
                let seq = self.model.begin_load();
                self.dispatch_load(seq);
                cx.toast("Folder created");
            }
            Err(err) => self.new_folder = Some((name, Some(err.to_string()))),
        }
    }

    pub fn pick_filter_menu(&self, cx: &mut Cx<Msg>) {
        let mut items: Vec<Item<Msg>> = self
            .request
            .filters
            .iter()
            .enumerate()
            .map(|(i, f)| {
                Item::new(kinds::label(f), Msg::SelectFilter(Some(i)))
                    .checked(self.active_filter == Some(i))
            })
            .collect();
        // Many programs bring their own.
        if !self.request.filters.iter().any(kinds::is_any) {
            items.push(
                Item::new("All files", Msg::SelectFilter(None))
                    .checked(self.active_filter.is_none()),
            );
        }
        cx.menu(items);
    }

    pub fn pick_choice_menu(&self, i: usize, cx: &mut Cx<Msg>) {
        if let Some(c) = self.choices.get(i) {
            let items = c
                .options
                .iter()
                .map(|(oid, olabel)| {
                    Item::new(olabel.clone(), Msg::SelectChoice(i, oid.clone()))
                        .checked(c.selected == *oid)
                })
                .collect();
            cx.menu(items);
        }
    }

    pub fn start_path_edit(&mut self) -> Task<Msg> {
        let text = self
            .model
            .location
            .folder()
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_default();
        self.path_edit = Some(text);
        Task::batch([operation::focus(PATH_ID), operation::select_all(PATH_ID)])
    }
}

pub fn resolve_start_dir(req: &PickerRequest, home: &Path) -> PathBuf {
    if let Some(bytes) = &req.current_folder {
        let p = path_from_bytes(bytes);
        if p.is_dir() {
            return p;
        }
    }
    if let Some(last) = load_last_folder(&req.app_key) {
        return last;
    }
    if home.is_dir() {
        home.to_path_buf()
    } else {
        PathBuf::from("/")
    }
}

pub fn fallback_request() -> PickerRequest {
    PickerRequest {
        mode: PickerMode::OpenFile {
            multiple: false,
            directory: false,
        },
        app_key: "nexus-portal-files".into(),
        app_name: "Files".into(),
        parent_window: None,
        title: "Choose a file".into(),
        accept_label: "Open".into(),
        current_folder: None,
        filters: Vec::new(),
        current_filter: None,
        choices: Vec::new(),
    }
}
