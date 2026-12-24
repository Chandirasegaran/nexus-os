//! Job queue management: enqueue, start next, pause/resume, cancel, reorder, clear.

use nexus_fs::{Control, Extra, Op, Progress, Report};
use std::path::PathBuf;
use std::sync::Arc;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum JobStatus {
    Queued,
    Running,
    Paused,
    Done,
    Failed,
    Stopped,
}

impl JobStatus {
    pub fn label(self) -> &'static str {
        match self {
            JobStatus::Queued => "Queued",
            JobStatus::Running => "Running",
            JobStatus::Paused => "Paused",
            JobStatus::Done => "Done",
            JobStatus::Failed => "Failed",
            JobStatus::Stopped => "Stopped",
        }
    }

    pub fn active(self) -> bool {
        matches!(self, JobStatus::Running | JobStatus::Paused)
    }
}

#[derive(Debug, Clone)]
pub struct JobSpec {
    pub title: String,
    pub op: Op,
    pub extra: Extra,
    pub open_after: bool,
    pub refresh_after: bool,
    pub par2_after: u8,
}

pub struct QueueEntry {
    pub id: u64,
    pub title: String,
    pub status: JobStatus,
    pub progress: Progress,
    pub summary: String,
    pub made: Option<PathBuf>,
    pub spec: Option<JobSpec>,
    pub ctl: Option<Arc<Control>>,
}

#[derive(Default)]
pub struct JobQueue {
    next_id: u64,
    pub entries: Vec<QueueEntry>,
}

impl JobQueue {
    pub fn push(&mut self, spec: JobSpec) -> u64 {
        self.next_id += 1;
        let id = self.next_id;
        self.entries.push(QueueEntry {
            id,
            title: spec.title.clone(),
            status: JobStatus::Queued,
            progress: Progress::default(),
            summary: String::new(),
            made: None,
            spec: Some(spec),
            ctl: None,
        });
        id
    }

    pub fn active(&self) -> Option<&QueueEntry> {
        self.entries.iter().find(|e| e.status.active())
    }

    pub fn active_mut(&mut self) -> Option<&mut QueueEntry> {
        self.entries.iter_mut().find(|e| e.status.active())
    }

    pub fn take_next_ready(&mut self) -> Option<(u64, JobSpec)> {
        if self.active().is_some() {
            return None;
        }
        let entry = self
            .entries
            .iter_mut()
            .find(|e| e.status == JobStatus::Queued)?;
        let spec = entry.spec.clone()?;
        entry.status = JobStatus::Running;
        Some((entry.id, spec))
    }

    pub fn toggle_pause(&mut self, id: u64) {
        if let Some(entry) = self
            .entries
            .iter_mut()
            .find(|e| e.id == id && e.status.active())
            && let Some(ctl) = &entry.ctl
        {
            let pause = !ctl.paused();
            ctl.pause(pause);
            entry.status = if pause {
                JobStatus::Paused
            } else {
                JobStatus::Running
            };
        }
    }

    pub fn cancel(&mut self, id: u64) {
        if let Some(entry) = self.entries.iter_mut().find(|e| e.id == id) {
            match entry.status {
                JobStatus::Queued => {
                    entry.status = JobStatus::Stopped;
                    entry.summary = "Stopped before starting.".into();
                }
                JobStatus::Running | JobStatus::Paused => {
                    if let Some(ctl) = &entry.ctl {
                        ctl.cancel();
                    }
                }
                _ => {}
            }
        }
    }

    pub fn move_up(&mut self, id: u64) {
        let Some(pos) = self.entries.iter().position(|e| e.id == id) else {
            return;
        };
        if pos > 0
            && self.entries[pos].status == JobStatus::Queued
            && self.entries[pos - 1].status == JobStatus::Queued
        {
            self.entries.swap(pos, pos - 1);
        }
    }

    pub fn remove_queued(&mut self, id: u64) {
        self.entries
            .retain(|e| !(e.id == id && e.status == JobStatus::Queued));
    }

    /// Forget what has not started.
    pub fn drop_queued(&mut self) {
        self.entries.retain(|e| e.status != JobStatus::Queued);
    }

    pub fn clear_finished(&mut self) {
        self.entries
            .retain(|e| e.status == JobStatus::Queued || e.status.active());
    }

    pub fn finish(
        &mut self,
        id: u64,
        report: &Report,
    ) -> Option<(String, Option<PathBuf>, bool, bool, u8)> {
        let entry = self.entries.iter_mut().find(|e| e.id == id)?;
        entry.ctl = None;
        let made = report.made.first().cloned();
        let summary = build_summary(report, made.as_ref());
        entry.status = if report.cancelled {
            JobStatus::Stopped
        } else if !report.errors.is_empty() && made.is_none() && report.note.is_none() {
            JobStatus::Failed
        } else {
            JobStatus::Done
        };
        entry.summary = summary.clone();
        entry.made = made.clone();
        let (open_after, refresh_after, par2_after) =
            entry.spec.as_ref().map_or((false, false, 0), |s| {
                (s.open_after, s.refresh_after, s.par2_after)
            });
        Some((summary, made, open_after, refresh_after, par2_after))
    }

    pub fn has_pending(&self) -> bool {
        self.entries
            .iter()
            .any(|e| e.status == JobStatus::Queued || e.status.active())
    }
}

fn build_summary(report: &Report, made: Option<&PathBuf>) -> String {
    if report.cancelled {
        return "Stopped.".into();
    }
    let mut base = if let Some(note) = &report.note {
        note.clone()
    } else if let Some(p) = made {
        format!(
            "Made {}",
            p.file_name().unwrap_or_default().to_string_lossy()
        )
    } else {
        "Done.".into()
    };
    if let Some((path, why)) = report.errors.first() {
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        base = format!("{base} ({} not done: {name}: {why})", report.errors.len());
    }
    base
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dummy_spec(title: &str) -> JobSpec {
        JobSpec {
            title: title.into(),
            op: Op::TestArchive {
                archive: PathBuf::from("/tmp/a.zip"),
            },
            extra: Extra::default(),
            open_after: false,
            refresh_after: false,
            par2_after: 0,
        }
    }

    #[test]
    fn queue_orders_starts_and_cancels() {
        let mut q = JobQueue::default();
        let a = q.push(dummy_spec("First"));
        let b = q.push(dummy_spec("Second"));
        q.move_up(b);
        assert_eq!(q.entries[0].id, b);
        let (started, _) = q.take_next_ready().unwrap();
        assert_eq!(started, b);
        // Only one active job starts at a time.
        assert!(q.take_next_ready().is_none());
        q.cancel(a);
        assert_eq!(q.entries[1].status, JobStatus::Stopped);
        q.finish(b, &Report::default());
        assert!(!q.has_pending());
        q.clear_finished();
        assert!(q.entries.is_empty());
    }
}
