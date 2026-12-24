//! Primary message routing, archive opening, worker responses, and file pickers.

use crate::app::{Archives, Msg, Pick, Sheet, Then, beside};
use crate::chooser;
use crate::model::{self, FilterKind, Page};
use crate::worker::{WorkReq, WorkResult};
use iced::Task;
use iced::clipboard;
use iced::widget::{Id, operation};
use nexus_app::{Cx, Dialog};
use nexus_fs::archive::{Format, ListError, Listing, Par2Action};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::Ordering;

pub fn search_id() -> Id {
    Id::new("archive-search")
}

pub fn list_id() -> Id {
    Id::new("archive-list")
}

pub fn field_id() -> Id {
    Id::new("archive-field")
}

impl Archives {
    pub fn show(&mut self) {
        self.rows = model::rows(
            &self.listing.items,
            &self.folder,
            &self.query,
            self.filter,
            &self.glob_filter,
        );
        self.at = self.at.min(self.rows.len().saturating_sub(1));
    }

    pub fn open(&mut self, path: PathBuf) -> Task<Msg> {
        let abs = std::path::absolute(&path).unwrap_or(path);
        self.path = Some(abs.clone());
        self.tools.target = Some(abs);
        self.tools.checksums = None;
        self.tools.checksum_error = None;
        self.tools.note = None;
        self.password = None;
        self.listing = Listing::default();
        self.folder = PathBuf::new();
        self.query.clear();
        self.filter = FilterKind::All;
        self.glob_filter.clear();
        self.chosen.clear();
        self.at = 0;
        self.done = None;
        self.page = Page::Browse;
        self.read()
    }

    pub fn read(&mut self) -> Task<Msg> {
        let Some(path) = self.path.clone() else {
            return Task::none();
        };
        self.stop.store(true, Ordering::Relaxed);
        self.stop = Arc::default();
        self.reading_seq += 1;
        self.loading = true;
        self.error = None;
        self.show();
        let req = WorkReq::List {
            seq: self.reading_seq,
            path,
            password: self.password.clone(),
            stop: self.stop.clone(),
        };
        if !self.worker.send(req) {
            self.loading = false;
            self.error = Some("Background worker is busy; try again.".into());
        }
        Task::none()
    }

    pub fn load_compress_sources(&mut self, sources: Vec<PathBuf>) {
        self.page = Page::Create;
        if sources.is_empty() {
            return;
        }
        let abs: Vec<PathBuf> = sources
            .into_iter()
            .map(|p| std::path::absolute(&p).unwrap_or(p))
            .collect();
        if let Some(parent) = abs.first().and_then(|p| p.parent()) {
            self.create.dest = parent.to_path_buf();
        }
        self.create.name = match &abs[..] {
            // A folder keeps its whole name, dots and all.
            [one] if one.is_dir() => one.file_name(),
            [one] => one.file_stem(),
            _ => None,
        }
        .map_or_else(|| "Archive".into(), |n| n.to_string_lossy().into_owned());
        self.create.sources = abs;
    }

    pub fn handle(&mut self, message: Msg, cx: &mut Cx<Msg>) -> Task<Msg> {
        match message {
            Msg::Page(p) => self.page = p,
            Msg::Worker(res) => return self.handle_worker(res, cx),
            Msg::Ask(what) => return self.ask_picker(what),
            Msg::Picked(what, None) => {
                // Picker returned None when portal is unavailable; user is informed by toast.
                let _ = what;
                cx.toast("The file window is not ready here");
            }
            Msg::Picked(what, Some(paths)) => return self.handle_picked(what, paths),
            Msg::Search(_)
            | Msg::Filter(_)
            | Msg::GlobFilter(_)
            | Msg::Overwrite(_)
            | Msg::Click(_)
            | Msg::Activate(_)
            | Msg::Choose(_)
            | Msg::SelectAll
            | Msg::ClearChosen
            | Msg::Enter(_)
            | Msg::OpenInside(_)
            | Msg::Up
            | Msg::Scrolled(_, _)
            | Msg::Unpack(_)
            | Msg::BrowseMenu
            | Msg::RowMenu(_)
            | Msg::AskNewFolder
            | Msg::AskRename(_)
            | Msg::DeleteChosen
            | Msg::SaveBack(_)
            | Msg::AskComment => return self.handle_browse(message, cx),
            Msg::Job(_, _)
            | Msg::PauseJob(_)
            | Msg::CancelJob(_)
            | Msg::MoveJobUp(_)
            | Msg::RemoveJob(_)
            | Msg::ClearQueue
            | Msg::Answer(_)
            | Msg::SheetField(_)
            | Msg::AcceptSheet
            | Msg::DismissSheet
            | Msg::Help
            | Msg::CloseAfter
            | Msg::StopAndClose
            | Msg::ShowMade(_)
            | Msg::Surface(_)
            | Msg::Drag(_)
            | Msg::FileDropped(_)
            | Msg::Key(_) => return self.handle_window_or_queue(message, cx),
            other => return self.handle_create_or_tools(other, cx),
        }
        Task::none()
    }

    fn handle_browse(&mut self, message: Msg, cx: &mut Cx<Msg>) -> Task<Msg> {
        match message {
            Msg::Search(q) => {
                self.query = q;
                self.at = 0;
                self.show();
            }
            Msg::Filter(f) => {
                self.filter = f;
                self.at = 0;
                self.show();
            }
            Msg::GlobFilter(g) => {
                self.glob_filter = g;
                self.at = 0;
                self.show();
            }
            Msg::Overwrite(o) => self.overwrite = o,
            Msg::Click(i) => self.at = i.min(self.rows.len().saturating_sub(1)),
            Msg::Activate(i) => return self.activate_row(i, cx),
            Msg::Choose(i) => {
                if let Some(row) = self.rows.get(i) {
                    self.at = i;
                    if !self.chosen.remove(&row.path) {
                        self.chosen.insert(row.path.clone());
                    }
                }
            }
            Msg::SelectAll => self.chosen = self.rows.iter().map(|r| r.path.clone()).collect(),
            Msg::ClearChosen => self.chosen.clear(),
            Msg::Enter(path) => {
                self.folder = path;
                self.query.clear();
                self.at = 0;
                self.show();
                return self.step(0);
            }
            Msg::OpenInside(entry) => return self.open_entry_inside(entry, cx),
            Msg::Up => self.up(),
            Msg::Scrolled(y, height) => (self.scroll, self.view_height) = (y, height),
            Msg::Unpack(chosen) => return self.unpack_beside(chosen),
            Msg::BrowseMenu => self.open_browse_menu(cx),
            Msg::RowMenu(i) => self.open_row_menu(i, cx),
            Msg::AskNewFolder => {
                return self.open_input_sheet(Sheet::NewFolder {
                    value: String::new(),
                });
            }
            Msg::AskRename(path) => {
                let value = path
                    .file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into_owned();
                return self.open_input_sheet(Sheet::Rename { from: path, value });
            }
            Msg::DeleteChosen => return self.delete_chosen(),
            Msg::SaveBack(save) => return self.handle_save_back(save),
            Msg::AskComment => {
                let value = self.listing.comment.clone().unwrap_or_default();
                return self.open_input_sheet(Sheet::Comment { value });
            }
            _ => {}
        }
        Task::none()
    }

    pub fn activate_row(&mut self, i: usize, cx: &mut Cx<Msg>) -> Task<Msg> {
        let Some(row) = self.rows.get(i).cloned() else {
            return Task::none();
        };
        self.at = i;
        if row.dir {
            self.handle(Msg::Enter(row.path), cx)
        } else {
            self.handle(Msg::OpenInside(row.path), cx)
        }
    }

    /// Ask for the password first when the archive is locked and none is in.
    pub fn locked_first(&mut self, then: Msg) -> Option<Task<Msg>> {
        (self.listing.locked && self.password.is_none()).then(|| {
            self.open_input_sheet(Sheet::Password {
                value: String::new(),
                wrong: false,
                then: Then::Again(Box::new(then)),
            })
        })
    }

    fn open_entry_inside(&mut self, entry: PathBuf, cx: &mut Cx<Msg>) -> Task<Msg> {
        let Some(archive) = self.path.clone() else {
            return Task::none();
        };
        if let Some(ask) = self.locked_first(Msg::OpenInside(entry.clone())) {
            return ask;
        }
        self.open_seq += 1;
        if !self.worker.send(WorkReq::OpenInside {
            seq: self.open_seq,
            archive,
            entry,
            password: self.password.clone(),
            writable: self.listing.writable,
        }) {
            cx.toast("Background worker is busy; try again");
        }
        Task::none()
    }

    fn unpack_beside(&mut self, chosen: bool) -> Task<Msg> {
        if let Some(dest) = self
            .path
            .as_deref()
            .and_then(Path::parent)
            .map(Path::to_owned)
            && (!chosen || !self.chosen.is_empty())
        {
            return self.unpack(chosen, dest);
        }
        Task::none()
    }

    fn open_input_sheet(&mut self, sheet: Sheet) -> Task<Msg> {
        self.sheet = Some(sheet);
        operation::focus(field_id())
    }

    fn handle_window_or_queue(&mut self, message: Msg, cx: &mut Cx<Msg>) -> Task<Msg> {
        match message {
            Msg::Job(id, event) => return self.handle_job_event(id, &event, cx),
            Msg::PauseJob(id) => self.queue.toggle_pause(id),
            Msg::CancelJob(id) => {
                self.queue.cancel(id);
                return self.pump_queue();
            }
            Msg::MoveJobUp(id) => self.queue.move_up(id),
            Msg::RemoveJob(id) => self.queue.remove_queued(id),
            Msg::ClearQueue => self.queue.clear_finished(),
            Msg::Answer(a) => {
                if let Some(reply) = self.pending.take() {
                    let _ = reply.send(a);
                }
            }
            Msg::SheetField(text) => self.update_sheet_field(text),
            Msg::AcceptSheet => return self.accept_sheet(cx),
            Msg::DismissSheet => self.dismiss_sheet(),
            Msg::Help => self.sheet = Some(Sheet::Help),
            Msg::CloseAfter => cx.dialog(Dialog {
                title: "A job is still running".into(),
                body: "Closing stops it. The archive you started from stays as it was.".into(),
                actions: vec![
                    ("Keep working", None),
                    ("Stop and close", Some(Msg::StopAndClose)),
                ],
            }),
            Msg::StopAndClose => {
                self.closing = true;
                self.queue.drop_queued();
                match self.queue.active().and_then(|a| a.ctl.clone()) {
                    Some(ctl) => ctl.cancel(),
                    None => cx.close(),
                }
            }
            Msg::ShowMade(path) => return self.show_in_folder(path, cx),
            Msg::Surface(key) => self.surface_key = key,
            Msg::Drag(drag) => return self.handle_drag(drag, cx),
            Msg::FileDropped(path) => return self.handle_drop_paths(vec![path], cx),
            Msg::Key(k) => return self.typed(k, cx),
            _ => {}
        }
        Task::none()
    }

    fn handle_create_or_tools(&mut self, msg: Msg, cx: &mut Cx<Msg>) -> Task<Msg> {
        match msg {
            Msg::CreateName(s) => self.create.name = s,
            Msg::CreateFormat(i) => self.create.format_idx = i.min(Format::ALL.len() - 1),
            Msg::CreateLevel(l) => self.create.level = l.min(9) as u8,
            Msg::CreateSolid(b) => self.create.solid = b,
            Msg::CreateDict(mb) => self.create.dict_mb = mb,
            Msg::CreateThreads(t) => self.create.threads = t,
            Msg::CreatePassword(s) => self.create.password = s,
            Msg::CreateHideNames(b) => self.create.hide_names = b,
            Msg::CreateSplit(mb) => self.create.split_mb = mb,
            Msg::CreatePar2(pct) => self.create.par2_pct = pct,
            Msg::CreateInclude(s) => self.create.include = s,
            Msg::CreateExclude(s) => self.create.exclude = s,
            Msg::CreateComment(s) => self.create.comment = s,
            Msg::CreateClearSources => self.create.sources.clear(),
            Msg::CreateRemoveSource(i) => {
                if i < self.create.sources.len() {
                    self.create.sources.remove(i);
                }
            }
            Msg::PickProfile(i) => self.apply_profile(i),
            Msg::AskSaveProfile => {
                return self.open_input_sheet(Sheet::SaveProfile {
                    value: String::new(),
                });
            }
            Msg::DeleteProfile(i) => {
                if self.profiles.delete_custom(i).unwrap_or(false) {
                    self.create.profile_idx = 0;
                    cx.toast("Profile removed");
                }
            }
            Msg::StartCreate => return self.start_create(cx),
            Msg::TestArchive => return self.start_test(cx),
            Msg::ComputeChecksums(entry) => return self.start_checksums(entry),
            Msg::VerifyHash(h) => self.tools.verify_hash = h,
            Msg::CopyHash(h) => {
                cx.toast("Copied");
                return clipboard::write(h);
            }
            Msg::ConvertFormat(i) => self.tools.convert_format = i.min(Format::ALL.len() - 1),
            Msg::ConvertLevel(l) => self.tools.convert_level = l.min(9) as u8,
            Msg::ConvertSolid(b) => self.tools.convert_solid = b,
            Msg::ConvertPassword(p) => self.tools.convert_password = p,
            Msg::ConvertSplit(mb) => self.tools.convert_split_mb = mb,
            Msg::StartConvert => return self.start_convert(cx),
            Msg::RepairZip => return self.start_repair_zip(cx),
            Msg::Par2Redundancy(pct) => self.tools.par2_pct = pct,
            Msg::Par2Create => return self.start_par2(Par2Action::Create(self.tools.par2_pct), cx),
            Msg::Par2Verify => return self.start_par2(Par2Action::Verify, cx),
            Msg::Par2Repair => return self.start_par2(Par2Action::Repair, cx),
            _ => {}
        }
        Task::none()
    }

    fn handle_worker(&mut self, res: WorkResult, cx: &mut Cx<Msg>) -> Task<Msg> {
        match res {
            WorkResult::Listed(seq, got) if seq == self.reading_seq => {
                self.loading = false;
                match got {
                    Ok(listing) => {
                        self.listing = listing;
                        self.show();
                    }
                    Err(ListError::Password { wrong }) => {
                        self.password = None;
                        return self.open_input_sheet(Sheet::Password {
                            value: String::new(),
                            wrong,
                            then: Then::List,
                        });
                    }
                    Err(ListError::Other(why)) => self.error = Some(why),
                }
            }
            WorkResult::Checksums(seq, label, res) if seq == self.checksum_seq => {
                self.tools.checksum_loading = false;
                match res {
                    Ok(c) => {
                        self.tools.checksums = Some((label, c));
                        self.tools.checksum_error = None;
                    }
                    Err(e) => self.tools.checksum_error = Some(e),
                }
            }
            WorkResult::OpenedInside(seq, res) if seq == self.open_seq => match res {
                Ok(opened) => {
                    self.worker
                        .watch_temp(&opened.temp_dir, opened.temp_path.clone());
                    self.opened_file = Some(opened);
                    cx.toast("Opened file");
                }
                Err(e) => cx.toast(e),
            },
            WorkResult::TempChanged(path) => {
                if let Some(opened) = &self.opened_file
                    && opened.temp_path == path
                    && opened.writable
                    && let Ok(meta) = std::fs::metadata(&path)
                    && (meta.len() != opened.initial_len
                        || meta.modified().ok() != opened.initial_mtime)
                {
                    self.save_back_prompt = Some(opened.clone());
                }
            }
            _ => {}
        }
        Task::none()
    }

    fn ask_picker(&self, what: Pick) -> Task<Msg> {
        let (title, many, folder) = match what {
            Pick::Open | Pick::ToolsTarget | Pick::RepairTarget | Pick::Par2Target => {
                ("Open an archive", false, false)
            }
            Pick::UnpackTo | Pick::CreateDest | Pick::ConvertDest => ("Choose folder", false, true),
            Pick::AddToArchive | Pick::CreateFiles => ("Choose files", true, false),
            Pick::CreateFolder => ("Choose folder to pack", false, true),
        };
        beside(move || chooser::open(title, many, folder).ok())
            .map(move |got| Msg::Picked(what, got.flatten()))
    }

    fn handle_picked(&mut self, what: Pick, mut paths: Vec<PathBuf>) -> Task<Msg> {
        if paths.is_empty() {
            return Task::none();
        }
        match what {
            Pick::Open => self.open(paths.remove(0)),
            Pick::UnpackTo => self.unpack(!self.chosen.is_empty(), paths.remove(0)),
            Pick::AddToArchive => self.add_to_archive(paths),
            Pick::CreateFiles | Pick::CreateFolder => {
                if self.create.sources.is_empty() {
                    self.load_compress_sources(paths);
                } else {
                    for p in paths {
                        if !self.create.sources.contains(&p) {
                            self.create.sources.push(p);
                        }
                    }
                }
                self.page = Page::Create;
                Task::none()
            }
            Pick::CreateDest => {
                self.create.dest = paths.remove(0);
                Task::none()
            }
            Pick::ToolsTarget => {
                let p = paths.remove(0);
                self.tools.target = Some(p.clone());
                self.tools.checksums = None;
                self.tools.note = None;
                let read = self.open(p);
                self.page = Page::Tools;
                read
            }
            Pick::ConvertDest => self.run_convert_to(paths.remove(0)),
            Pick::RepairTarget => {
                self.tools.target = Some(paths.remove(0));
                self.enqueue_repair_zip()
            }
            Pick::Par2Target => {
                self.tools.target = Some(paths.remove(0));
                Task::none()
            }
        }
    }
}
