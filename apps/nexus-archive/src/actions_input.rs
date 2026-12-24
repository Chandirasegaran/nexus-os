//! Context menus, modal sheets, drag-and-drop, external open, and keyboard navigation.

use crate::actions::{list_id, search_id};
use crate::app::{Archives, Msg, Pick, ROW, Sheet, Then, exchange_ref};
use crate::model::{self, Page};
use crate::profiles::Profile;
use crate::queue::JobSpec;
use iced::Task;
use iced::keyboard::{Key, key::Named};
use iced::widget::operation;
use nexus_app::{Cx, Item, KeyPress};
use nexus_exchange::{Action, Drag};
use nexus_fs::archive::{self, EditOp};
use nexus_fs::{Answer, Extra, Op};
use std::path::PathBuf;

impl Archives {
    pub fn open_browse_menu(&mut self, cx: &mut Cx<Msg>) {
        let has_archive = self.path.is_some();
        let writable = self.listing.writable;
        let has_sel = !self.chosen.is_empty() || self.rows.get(self.at).is_some();
        let mut items = Vec::new();
        if has_archive {
            items.push(Item::new("Unpack to\u{2026}", Msg::Ask(Pick::UnpackTo)));
            items.push(Item::new("Test integrity", Msg::TestArchive));
            items.push(Item::new("Archive checksums", Msg::ComputeChecksums(None)));
            if writable {
                items.push(Item::new("Add files\u{2026}", Msg::Ask(Pick::AddToArchive)));
                items.push(Item::new("New folder\u{2026}", Msg::AskNewFolder));
                if has_sel {
                    items.push(Item::new("Delete selected", Msg::DeleteChosen).detail("Del"));
                }
                items.push(Item::new("Edit comment\u{2026}", Msg::AskComment));
            }
            items.push(Item::new("Select all", Msg::SelectAll).detail("Ctrl+A"));
            items.push(Item::new("Clear selection", Msg::ClearChosen));
        }
        items.push(Item::new("Pack files\u{2026}", Msg::Ask(Pick::CreateFiles)));
        items.push(Item::new("Pack folder\u{2026}", Msg::Ask(Pick::CreateFolder)));
        cx.menu(items);
    }

    pub fn open_row_menu(&mut self, i: usize, cx: &mut Cx<Msg>) {
        let Some(row) = self.rows.get(i).cloned() else {
            return;
        };
        self.at = i;
        let mut items = Vec::new();
        if row.dir {
            items.push(Item::new("Open folder", Msg::Enter(row.path.clone())));
        } else {
            items.push(Item::new("Open file", Msg::OpenInside(row.path.clone())));
            items.push(Item::new(
                "Checksums",
                Msg::ComputeChecksums(Some(row.path.clone())),
            ));
        }
        if self.listing.writable {
            items.push(Item::new("Rename\u{2026}", Msg::AskRename(row.path.clone())).detail("F2"));
            items.push(Item::new("Delete", Msg::DeleteChosen).detail("Del"));
        }
        cx.menu(items);
    }

    pub fn update_sheet_field(&mut self, text: String) {
        match &mut self.sheet {
            Some(Sheet::Password { value, .. })
            | Some(Sheet::NewFolder { value })
            | Some(Sheet::Rename { value, .. })
            | Some(Sheet::Comment { value })
            | Some(Sheet::SaveProfile { value }) => *value = text,
            Some(Sheet::Help) | None => {}
        }
    }

    pub fn accept_sheet(&mut self, cx: &mut Cx<Msg>) -> Task<Msg> {
        match self.sheet.take() {
            Some(Sheet::Password { value, then, .. }) => self.accept_password(value, then),
            Some(Sheet::NewFolder { value }) => self.accept_new_folder(&value, cx),
            Some(Sheet::Rename { from, value }) => self.accept_rename(from, &value, cx),
            Some(Sheet::Comment { value }) => self.accept_comment(value),
            Some(Sheet::SaveProfile { value }) => self.accept_save_profile(value, cx),
            Some(Sheet::Help) | None => Task::none(),
        }
    }

    fn accept_password(&mut self, value: String, then: Then) -> Task<Msg> {
        match then {
            Then::List => {
                self.password = Some(value);
                self.read()
            }
            Then::Unpack(chosen, dest) => {
                self.password = Some(value);
                self.unpack(chosen, dest)
            }
            Then::Job(reply) => {
                self.password = Some(value.clone());
                let _ = reply.send(Answer::Password(value));
                Task::none()
            }
        }
    }

    fn accept_new_folder(&mut self, value: &str, cx: &mut Cx<Msg>) -> Task<Msg> {
        let Ok(name) = model::clean_entry_name(value) else {
            cx.toast("Enter a valid folder name");
            return Task::none();
        };
        let Some(archive) = self.path.clone() else {
            return Task::none();
        };
        self.enqueue(JobSpec {
            title: "Creating folder".into(),
            op: Op::ModifyArchive {
                archive,
                edit: EditOp::NewFolder {
                    path: self.folder.join(name),
                },
            },
            extra: Extra {
                password: self.password.clone(),
                ..Extra::default()
            },
            open_after: false,
            refresh_after: true,
            par2_after: 0,
        })
    }

    fn accept_rename(&mut self, from: PathBuf, value: &str, cx: &mut Cx<Msg>) -> Task<Msg> {
        let Ok(name) = model::clean_entry_name(value) else {
            cx.toast("Enter a valid name");
            return Task::none();
        };
        let Some(archive) = self.path.clone() else {
            return Task::none();
        };
        let to = from.with_file_name(name);
        self.enqueue(JobSpec {
            title: "Renaming entry".into(),
            op: Op::ModifyArchive {
                archive,
                edit: EditOp::Rename { from, to },
            },
            extra: Extra {
                password: self.password.clone(),
                ..Extra::default()
            },
            open_after: false,
            refresh_after: true,
            par2_after: 0,
        })
    }

    fn accept_comment(&mut self, value: String) -> Task<Msg> {
        let Some(archive) = self.path.clone() else {
            return Task::none();
        };
        self.enqueue(JobSpec {
            title: "Saving comment".into(),
            op: Op::ModifyArchive {
                archive,
                edit: EditOp::SetComment(value),
            },
            extra: Extra::default(),
            open_after: false,
            refresh_after: true,
            par2_after: 0,
        })
    }

    fn accept_save_profile(&mut self, value: String, cx: &mut Cx<Msg>) -> Task<Msg> {
        let profile = Profile {
            name: value,
            format_idx: self.create.format_idx,
            level: self.create.level,
            solid: self.create.solid,
            dict_mb: self.create.dict_mb,
            threads: self.create.threads,
            hide_names: self.create.hide_names,
            split_mb: self.create.split_mb,
            par2_pct: self.create.par2_pct,
            include: self.create.include.clone(),
            exclude: self.create.exclude.clone(),
            builtin: false,
        };
        match self.profiles.save_profile(profile) {
            Ok(()) => {
                self.create.profile_idx = self.profiles.list.len().saturating_sub(1);
                cx.toast("Profile saved");
            }
            Err(e) => cx.toast(e),
        }
        Task::none()
    }

    pub fn dismiss_sheet(&mut self) {
        if let Some(Sheet::Password {
            then: Then::Job(reply),
            ..
        }) = self.sheet.take()
        {
            let _ = reply.send(Answer::Cancel);
        }
    }

    pub fn handle_drag(&mut self, drag: Drag, cx: &mut Cx<Msg>) -> Task<Msg> {
        match drag {
            Drag::Over { .. } => {
                self.drag_over = true;
                if let Some(ex) = exchange_ref() {
                    ex.accept(Some(Action::Copy));
                }
                Task::none()
            }
            Drag::Leave | Drag::Ended => {
                self.drag_over = false;
                Task::none()
            }
            Drag::Drop { uris, .. } => {
                self.drag_over = false;
                let paths = model::parse_uri_list(&uris);
                self.handle_drop_paths(paths, cx)
            }
        }
    }

    pub fn handle_drop_paths(&mut self, paths: Vec<PathBuf>, cx: &mut Cx<Msg>) -> Task<Msg> {
        if paths.is_empty() {
            return Task::none();
        }
        if self.page == Page::Create {
            for p in paths {
                if !self.create.sources.contains(&p) {
                    self.create.sources.push(p);
                }
            }
            return Task::none();
        }
        if paths.len() == 1
            && let Some(name) = paths[0].file_name()
            && archive::can_extract(name)
            && self.path.is_none()
        {
            return self.open(paths[0].clone());
        }
        if self.path.is_some() && self.listing.writable {
            cx.toast(format!("Adding {} items to archive", paths.len()));
            return self.add_to_archive(paths);
        }
        if paths.len() == 1
            && let Some(name) = paths[0].file_name()
            && archive::can_extract(name)
        {
            return self.open(paths[0].clone());
        }
        self.load_compress_sources(paths);
        Task::none()
    }

    pub fn show_in_folder(&self, path: Option<PathBuf>, cx: &mut Cx<Msg>) -> Task<Msg> {
        let target = path.or_else(|| self.done.as_ref().and_then(|d| d.1.clone()));
        if let Some(made) = target {
            let dir = if made.is_dir() {
                made.as_path()
            } else {
                made.parent().unwrap_or(&made)
            };
            match std::process::Command::new("xdg-open").arg(dir).spawn() {
                Ok(mut child) => {
                    std::thread::spawn(move || {
                        let _ = child.wait();
                    });
                }
                Err(_) => cx.toast("No program to show folders"),
            }
        }
        Task::none()
    }

    pub fn step(&mut self, to: usize) -> Task<Msg> {
        self.at = to.min(self.rows.len().saturating_sub(1));
        let top = self.at as f32 * ROW;
        let y = if top < self.scroll {
            top
        } else if top + ROW > self.scroll + self.view_height {
            top + ROW - self.view_height
        } else {
            return Task::none();
        };
        self.scroll = y;
        operation::scroll_to(list_id(), operation::AbsoluteOffset { x: 0.0, y })
    }

    pub fn up(&mut self) {
        let from = self.folder.clone();
        if self.folder.pop() {
            self.show();
            self.at = self.rows.iter().position(|r| r.path == from).unwrap_or(0);
        }
    }

    pub fn typed(&mut self, k: KeyPress, cx: &mut Cx<Msg>) -> Task<Msg> {
        let named = match k.key {
            Key::Named(n) => Some(n),
            _ => None,
        };
        if self.sheet.is_some() {
            return match named {
                Some(Named::Tab) if k.modifiers.shift() => operation::focus_previous(),
                Some(Named::Tab) => operation::focus_next(),
                _ => Task::none(),
            };
        }
        if k.modifiers.control() {
            return self.typed_ctrl(k, cx);
        }
        if self.page != Page::Browse {
            return match named {
                Some(Named::F1) => self.handle(Msg::Help, cx),
                Some(Named::Tab) if k.modifiers.shift() => operation::focus_previous(),
                Some(Named::Tab) => operation::focus_next(),
                _ => Task::none(),
            };
        }
        self.typed_browse(named, k.captured, cx)
    }

    fn typed_ctrl(&mut self, k: KeyPress, cx: &mut Cx<Msg>) -> Task<Msg> {
        let c = match &k.key {
            Key::Character(c) => c.as_str(),
            _ => "",
        };
        match c {
            "o" => self.handle(Msg::Ask(Pick::Open), cx),
            "f" => {
                self.page = Page::Browse;
                operation::focus(search_id())
            }
            "e" => self.handle(Msg::Unpack(!self.chosen.is_empty()), cx),
            "1" | "2" | "3" | "4" => {
                let i = c.parse::<usize>().unwrap_or(1) - 1;
                self.page = Page::ALL[i];
                Task::none()
            }
            "a" if !k.captured && self.page == Page::Browse => {
                self.chosen = self.rows.iter().map(|r| r.path.clone()).collect();
                Task::none()
            }
            _ => Task::none(),
        }
    }

    fn typed_browse(&mut self, named: Option<Named>, captured: bool, cx: &mut Cx<Msg>) -> Task<Msg> {
        match named {
            Some(Named::F1) => self.handle(Msg::Help, cx),
            Some(Named::F2) if !captured && self.listing.writable => {
                if let Some(row) = self.rows.get(self.at).cloned() {
                    return self.handle(Msg::AskRename(row.path), cx);
                }
                Task::none()
            }
            Some(Named::Delete) if !captured && self.listing.writable => self.delete_chosen(),
            Some(Named::ArrowDown) => self.step(self.at + 1),
            Some(Named::ArrowUp) => self.step(self.at.saturating_sub(1)),
            Some(Named::PageDown) => self.step(self.at + 10),
            Some(Named::PageUp) => self.step(self.at.saturating_sub(10)),
            Some(Named::Home) if !captured => self.step(0),
            Some(Named::End) if !captured => self.step(usize::MAX),
            Some(Named::Space) if !captured => self.handle(Msg::Choose(self.at), cx),
            Some(Named::Enter) if !captured => {
                if let Some(row) = self.rows.get(self.at).cloned() {
                    return if row.dir {
                        self.handle(Msg::Enter(row.path), cx)
                    } else {
                        self.handle(Msg::OpenInside(row.path), cx)
                    };
                }
                Task::none()
            }
            Some(Named::Backspace) if !captured => {
                self.up();
                Task::none()
            }
            Some(Named::Escape) => {
                if !self.query.is_empty() {
                    return self.handle(Msg::Search(String::new()), cx);
                }
                self.chosen.clear();
                self.done = None;
                Task::none()
            }
            _ => Task::none(),
        }
    }
}
