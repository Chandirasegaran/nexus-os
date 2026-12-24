//! Job queue execution, archive mutations, conversion, testing, repair, and PAR2.

use crate::actions::field_id;
use crate::app::{Archives, Msg, Sheet, Then};
use crate::model::{self, Page};
use crate::queue::JobSpec;
use crate::worker::WorkReq;
use iced::Task;
use iced::futures::channel::mpsc::unbounded;
use iced::widget::operation;
use nexus_app::{Cx, Dialog};
use nexus_fs::archive::{EditOp, Format, Overwrite, PackOptions, Par2Action};
use nexus_fs::{Answer, Env, Event, Extra, Op, Question, Report, start_with};
use std::path::{Path, PathBuf};
use std::sync::Arc;

impl Archives {
    pub fn enqueue(&mut self, spec: JobSpec) -> Task<Msg> {
        self.queue.push(spec);
        self.pump_queue()
    }

    pub fn pump_queue(&mut self) -> Task<Msg> {
        let Some((id, spec)) = self.queue.take_next_ready() else {
            return Task::none();
        };
        let (tx, rx) = unbounded();
        let ctl = start_with(Env::from_system(), spec.op, spec.extra, move |e| {
            // Channel receiver is dropped only if the window closed.
            let _ = tx.unbounded_send(Arc::new(e));
        });
        if let Some(entry) = self.queue.active_mut() {
            entry.ctl = Some(ctl);
        }
        self.done = None;
        Task::run(rx, move |e| Msg::Job(id, e))
    }

    pub fn unpack(&mut self, chosen: bool, dest: PathBuf) -> Task<Msg> {
        let Some(path) = self.path.clone() else {
            return Task::none();
        };
        if self.listing.locked && self.password.is_none() {
            self.sheet = Some(Sheet::Password {
                value: String::new(),
                wrong: false,
                then: Then::Unpack(chosen, dest),
            });
            return operation::focus(field_id());
        }
        let extra = Extra {
            only: chosen.then(|| self.chosen.clone()),
            password: self.password.clone(),
            overwrite: self.overwrite,
            pack: PackOptions {
                include: model::split_patterns(&self.glob_filter),
                ..PackOptions::default()
            },
        };
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        self.enqueue(JobSpec {
            title: format!("Unpacking {name}"),
            op: Op::Extract {
                archive: path,
                dest,
            },
            extra,
            open_after: false,
            refresh_after: false,
            par2_after: 0,
        })
    }

    pub fn handle_job_event(&mut self, id: u64, event: &Event, cx: &mut Cx<Msg>) -> Task<Msg> {
        match event {
            Event::Waiting => {}
            Event::Progress(p) => {
                if let Some(e) = self.queue.entries.iter_mut().find(|e| e.id == id) {
                    e.progress = p.clone();
                }
            }
            Event::Done(report) => return self.finish_job(id, report, cx),
            Event::Ask(question, reply) => return self.ask_question(question, reply, cx),
        }
        Task::none()
    }

    fn finish_job(&mut self, id: u64, report: &Report, cx: &mut Cx<Msg>) -> Task<Msg> {
        let Some((said, made, open_after, refresh_after, par2_after)) =
            self.queue.finish(id, report)
        else {
            return Task::none();
        };
        if let Some((_, why)) = report.errors.first()
            && why.contains("password")
        {
            self.password = None;
        }
        if self.closing && !self.queue.has_pending() {
            cx.close();
            return Task::none();
        }
        self.done = Some((said.clone(), made.clone()));
        if self.page == Page::Tools {
            self.tools.note = Some(said);
        }
        let mut tasks = Vec::new();
        if par2_after > 0
            && !report.cancelled
            && let Some(made_path) = &made
        {
            tasks.push(self.enqueue(JobSpec {
                title: format!(
                    "Creating PAR2 ({par2_after}%) for {}",
                    made_path.file_name().unwrap_or_default().to_string_lossy()
                ),
                op: Op::Par2 {
                    path: made_path.clone(),
                    action: Par2Action::Create(par2_after),
                },
                extra: Extra::default(),
                open_after: false,
                refresh_after: false,
                par2_after: 0,
            }));
        }
        if open_after
            && !report.cancelled
            && let Some(p) = made
        {
            let done = self.done.take();
            tasks.push(self.open(p));
            self.done = done;
        } else if refresh_after && !report.cancelled {
            tasks.push(self.read());
        }
        tasks.push(self.pump_queue());
        Task::batch(tasks)
    }

    fn ask_question(
        &mut self,
        question: &Question,
        reply: &std::sync::mpsc::Sender<Answer>,
        cx: &mut Cx<Msg>,
    ) -> Task<Msg> {
        let say = |a| Some(Msg::Answer(a));
        let reply = reply.clone();
        let (title, body, actions) = match question {
            Question::TooBig { bytes, .. } => (
                "This unpacks to a great deal".to_owned(),
                format!(
                    "It is already past {} and far larger than the archive.",
                    model::size(*bytes)
                ),
                vec![
                    ("Go on", say(Answer::Continue)),
                    ("Stop", say(Answer::Cancel)),
                ],
            ),
            Question::Password { wrong, .. } => {
                self.sheet = Some(Sheet::Password {
                    value: String::new(),
                    wrong: *wrong,
                    then: Then::Job(reply),
                });
                return operation::focus(field_id());
            }
            Question::Clash {
                source,
                dest,
                can_replace,
            } => {
                let mut acts = vec![
                    ("Skip", say(Answer::Skip(false))),
                    ("Keep both", say(Answer::KeepBoth(false))),
                ];
                if *can_replace {
                    acts.push(("Replace", say(Answer::Replace(false))));
                }
                let name = source
                    .path
                    .file_name()
                    .unwrap_or_default()
                    .to_string_lossy();
                (
                    "File already exists".to_owned(),
                    format!(
                        "{name} ({}) already exists ({}).",
                        model::size(source.size),
                        model::size(dest.size)
                    ),
                    acts,
                )
            }
            Question::Error { path, what } => (
                "That did not work".to_owned(),
                format!("{}: {what}", path.display()),
                vec![
                    ("Skip", say(Answer::Skip(false))),
                    ("Stop", say(Answer::Cancel)),
                    ("Try again", say(Answer::Retry)),
                ],
            ),
            _ => {
                let _ = reply.send(Answer::Cancel);
                return Task::none();
            }
        };
        self.sheet = None;
        self.pending = Some(reply);
        cx.dialog(Dialog {
            title,
            body,
            actions,
        });
        Task::none()
    }

    pub fn add_to_archive(&mut self, sources: Vec<PathBuf>) -> Task<Msg> {
        let Some(archive) = self.path.clone() else {
            return Task::none();
        };
        self.enqueue(JobSpec {
            title: format!("Adding {} items", sources.len()),
            op: Op::ModifyArchive {
                archive,
                edit: EditOp::Add {
                    sources,
                    target_dir: self.folder.clone(),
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

    pub fn delete_chosen(&mut self) -> Task<Msg> {
        let Some(archive) = self.path.clone() else {
            return Task::none();
        };
        let mut entries: Vec<PathBuf> = self.chosen.iter().cloned().collect();
        if entries.is_empty()
            && let Some(row) = self.rows.get(self.at)
        {
            entries.push(row.path.clone());
        }
        if entries.is_empty() || !self.listing.writable {
            return Task::none();
        }
        self.chosen.clear();
        self.enqueue(JobSpec {
            title: format!("Removing {} items", entries.len()),
            op: Op::ModifyArchive {
                archive,
                edit: EditOp::Delete { entries },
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

    pub fn handle_save_back(&mut self, save: bool) -> Task<Msg> {
        let Some(opened) = self.save_back_prompt.take() else {
            return Task::none();
        };
        if !save {
            self.worker.stop_watch();
            return Task::none();
        }
        if let Ok(meta) = std::fs::metadata(&opened.temp_path)
            && let Some(cur) = &mut self.opened_file
        {
            cur.initial_len = meta.len();
            cur.initial_mtime = meta.modified().ok();
        }
        self.enqueue(JobSpec {
            title: format!(
                "Saving {} back",
                opened
                    .entry
                    .file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
            ),
            op: Op::ModifyArchive {
                archive: opened.archive,
                edit: EditOp::Replace {
                    entry: opened.entry,
                    file: opened.temp_path,
                },
            },
            extra: Extra {
                password: opened.password,
                ..Extra::default()
            },
            open_after: false,
            refresh_after: true,
            par2_after: 0,
        })
    }

    pub fn apply_profile(&mut self, i: usize) {
        let Some(p) = self.profiles.list.get(i).cloned() else {
            return;
        };
        self.create.profile_idx = i;
        self.create.format_idx = p.format_idx.min(Format::ALL.len() - 1);
        self.create.level = p.level;
        self.create.solid = p.solid;
        self.create.dict_mb = p.dict_mb;
        self.create.threads = p.threads;
        self.create.hide_names = p.hide_names;
        self.create.split_mb = p.split_mb;
        self.create.par2_pct = p.par2_pct;
        self.create.include = p.include;
        self.create.exclude = p.exclude;
    }

    pub fn start_create(&mut self, cx: &mut Cx<Msg>) -> Task<Msg> {
        if self.create.sources.is_empty() {
            cx.toast("Add files or a folder first");
            return Task::none();
        }
        let stem = self.create.name.trim();
        if stem.is_empty() {
            cx.toast("Enter an archive name");
            return Task::none();
        }
        let format = self.current_format();
        let name = format!("{stem}{}", format.ending());
        let password = (!self.create.password.is_empty() && format.supports_password())
            .then(|| self.create.password.clone());
        let pack = PackOptions {
            level: self.create.level,
            solid: self.create.solid,
            dict_mb: self.create.dict_mb,
            threads: self.create.threads,
            hide_names: self.create.hide_names,
            split_bytes: (self.create.split_mb > 0)
                .then(|| self.create.split_mb.saturating_mul(1024 * 1024)),
            include: model::split_patterns(&self.create.include),
            exclude: model::split_patterns(&self.create.exclude),
            comment: (!self.create.comment.trim().is_empty() && format.supports_comment())
                .then(|| self.create.comment.clone()),
            new_password: None,
        };
        let task = self.enqueue(JobSpec {
            title: format!("Packing {name}"),
            op: Op::Compress {
                sources: self.create.sources.clone(),
                dest: self.create.dest.clone(),
                name: name.into(),
                format,
            },
            extra: Extra {
                only: None,
                password,
                overwrite: Overwrite::Rename,
                pack,
            },
            open_after: self.create.split_mb == 0,
            refresh_after: false,
            // Recovery data covers one file, so split sets get none.
            par2_after: if self.create.split_mb == 0 {
                self.create.par2_pct
            } else {
                0
            },
        });
        self.page = Page::Queue;
        task
    }

    pub fn start_test(&mut self, cx: &mut Cx<Msg>) -> Task<Msg> {
        let Some(archive) = self.tools.target.clone().or_else(|| self.path.clone()) else {
            cx.toast("Open or choose an archive first");
            return Task::none();
        };
        let name = archive.file_name().unwrap_or_default().to_string_lossy();
        self.enqueue(JobSpec {
            title: format!("Testing {name}"),
            op: Op::TestArchive { archive },
            extra: Extra {
                password: self.password.clone(),
                ..Extra::default()
            },
            open_after: false,
            refresh_after: false,
            par2_after: 0,
        })
    }

    pub fn start_checksums(&mut self, entry: Option<PathBuf>) -> Task<Msg> {
        let Some(archive) = self.tools.target.clone().or_else(|| self.path.clone()) else {
            return Task::none();
        };
        if let Some(e) = &entry
            && let Some(ask) = self.locked_first(Msg::ComputeChecksums(Some(e.clone())))
        {
            return ask;
        }
        self.checksum_seq += 1;
        self.tools.checksum_loading = true;
        self.tools.checksum_error = None;
        let label = entry
            .as_ref()
            .unwrap_or(&archive)
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        if entry.is_some() {
            self.page = Page::Tools;
        }
        if !self.worker.send(WorkReq::Checksums {
            seq: self.checksum_seq,
            label,
            archive,
            entry,
            password: self.password.clone(),
        }) {
            self.tools.checksum_loading = false;
            self.tools.checksum_error = Some("Background worker is busy; try again.".into());
        }
        Task::none()
    }

    pub fn start_convert(&mut self, cx: &mut Cx<Msg>) -> Task<Msg> {
        let Some(archive) = self.tools.target.clone().or_else(|| self.path.clone()) else {
            cx.toast("Open or choose an archive first");
            return Task::none();
        };
        let dest = archive
            .parent()
            .map(Path::to_path_buf)
            .unwrap_or_else(|| self.create.dest.clone());
        self.run_convert_to(dest)
    }

    pub fn run_convert_to(&mut self, dest: PathBuf) -> Task<Msg> {
        let Some(archive) = self.tools.target.clone().or_else(|| self.path.clone()) else {
            return Task::none();
        };
        let format = Format::ALL[self.tools.convert_format.min(Format::ALL.len() - 1)];
        let stem = nexus_fs::archive::stem(archive.file_name().unwrap_or_default());
        let stem = stem.to_string_lossy();
        let name = format!("{stem}{}", format.ending());
        let new_password = (!self.tools.convert_password.is_empty() && format.supports_password())
            .then(|| self.tools.convert_password.clone());
        let task = self.enqueue(JobSpec {
            title: format!("Converting to {name}"),
            op: Op::Convert {
                archive,
                dest,
                name: name.into(),
                format,
            },
            extra: Extra {
                only: None,
                password: self.password.clone(),
                overwrite: Overwrite::Rename,
                pack: PackOptions {
                    level: self.tools.convert_level,
                    solid: self.tools.convert_solid,
                    split_bytes: (self.tools.convert_split_mb > 0)
                        .then(|| self.tools.convert_split_mb.saturating_mul(1024 * 1024)),
                    new_password,
                    ..PackOptions::default()
                },
            },
            open_after: false,
            refresh_after: false,
            par2_after: 0,
        });
        self.page = Page::Queue;
        task
    }

    pub fn start_repair_zip(&mut self, cx: &mut Cx<Msg>) -> Task<Msg> {
        if self.tools.target.is_none() && self.path.is_none() {
            cx.toast("Choose a damaged zip file first");
            return Task::none();
        }
        self.enqueue_repair_zip()
    }

    pub fn enqueue_repair_zip(&mut self) -> Task<Msg> {
        let Some(archive) = self.tools.target.clone().or_else(|| self.path.clone()) else {
            return Task::none();
        };
        let dest = archive
            .parent()
            .map(Path::to_path_buf)
            .unwrap_or_else(|| self.create.dest.clone());
        self.enqueue(JobSpec {
            title: format!(
                "Repairing {}",
                archive.file_name().unwrap_or_default().to_string_lossy()
            ),
            op: Op::RepairZip { archive, dest },
            extra: Extra::default(),
            open_after: true,
            refresh_after: false,
            par2_after: 0,
        })
    }

    pub fn start_par2(&mut self, action: Par2Action, cx: &mut Cx<Msg>) -> Task<Msg> {
        let Some(path) = self.tools.target.clone().or_else(|| self.path.clone()) else {
            cx.toast("Open or choose an archive first");
            return Task::none();
        };
        let verb = match action {
            Par2Action::Create(pct) => format!("Creating PAR2 ({pct}%)"),
            Par2Action::Verify => "Verifying PAR2".into(),
            Par2Action::Repair => "Repairing with PAR2".into(),
        };
        self.enqueue(JobSpec {
            title: verb,
            op: Op::Par2 { path, action },
            extra: Extra::default(),
            open_after: false,
            refresh_after: false,
            par2_after: 0,
        })
    }
}
