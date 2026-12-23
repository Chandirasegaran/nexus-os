//! Drag and drop: inside the window, between windows, and with other programs.
//! All of it goes through the compositor, so there is one way only.

use crate::actions::Kind;
use crate::app::{Files, Msg, exchange};
use crate::tab::Place;
use crate::{bars, sidebar, uri};
use iced::{Point, Task};
use nexus_app::Cx;
use nexus_exchange::{Action, Drag, GNOME_FILES, URI_LIST};
use nexus_fs::Op;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Spot {
    /// A folder shown in the view.
    Item(usize),
    /// The folder shown.
    Here,
    Side(usize),
    Tab(usize),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Target {
    pub spot: Spot,
    pub place: Place,
    pub action: Option<Action>,
}

fn device(p: &Path) -> Option<u64> {
    // Never asked of a network mount while the pointer moves.
    (!crate::app::gvfs(p)).then(|| p.symlink_metadata().ok().map(|m| m.dev()))?
}

impl Files {
    pub fn drag_out(&mut self) {
        let t = self.tab();
        let paths = t.paths();
        if paths.is_empty() || t.place == Place::Trash {
            return;
        }
        let Some(x) = exchange() else { return };
        let contents = vec![
            (URI_LIST.into(), uri::list(&paths)),
            (GNOME_FILES.into(), uri::gnome(false, &paths)),
        ];
        if x.drag(contents, paths.len()) {
            self.dragging = paths;
        }
    }

    fn spot(&self, p: Point) -> Option<(Spot, Place)> {
        if let Some(i) = bars::tab_at(self.tabs.len(), self.width, p) {
            return Some((Spot::Tab(i), self.tabs[i].place.clone()));
        }
        if self.side_at.contains(p) {
            let i = sidebar::row_at(&self.rows, self.side_at, p)?;
            return Some((Spot::Side(i), self.rows[i].place.clone()?));
        }
        if !self.view_at.contains(p) {
            return None;
        }
        let top = self.view_at.y + self.view_at.height - self.view_height();
        let t = self.tab();
        let at = Point::new(p.x - self.view_at.x, p.y - top + t.scroll);
        if let Some(i) = self.geometry().hit(at)
            && let Some(item) = t.item(i)
            && item.entry.is_dir()
            && t.place != Place::Trash
        {
            return Some((Spot::Item(i), Place::Folder(item.path.clone())));
        }
        Some((Spot::Here, t.place.clone()))
    }

    /// Move on the same disk, copy to another; Ctrl copies, Shift moves.
    /// Files of another program are only copied unless Shift says otherwise.
    fn action(&self, place: &Place) -> Option<Action> {
        let held = exchange().map_or((false, false), |x| x.held());
        let dest = match place {
            Place::Trash => return Some(Action::Move),
            Place::Folder(d) => d,
            _ => return None,
        };
        let own = &self.dragging;
        // Onto itself, or a folder into its own inside.
        if own.iter().any(|s| dest.starts_with(s)) {
            return None;
        }
        let same_folder = !own.is_empty() && own.iter().all(|s| s.parent() == Some(dest));
        match held {
            (_, true) => Some(Action::Copy),
            _ if same_folder => None,
            (true, _) => Some(Action::Move),
            _ if own.is_empty() => Some(Action::Copy),
            _ if own.first().and_then(|s| device(s)) == device(dest) => Some(Action::Move),
            _ => Some(Action::Copy),
        }
    }

    pub fn dragged(&mut self, drag: Drag, cx: &mut Cx<Msg>) -> Task<Msg> {
        self.width = cx.size.width;
        match drag {
            Drag::Over { x, y, .. } => {
                let target = self.spot(Point::new(x, y)).map(|(spot, place)| {
                    let action = self.action(&place);
                    Target {
                        spot,
                        place,
                        action,
                    }
                });
                if target != self.drop_on {
                    if let Some(e) = exchange() {
                        e.accept(target.as_ref().and_then(|t| t.action));
                    }
                    self.drop_on = target;
                }
                // Near the top or bottom the list moves along.
                if self.view_at.contains(Point::new(x, y)) {
                    let edge = 28.0;
                    let by = if y < self.view_at.y + edge {
                        -24.0
                    } else if y > self.view_at.y + self.view_at.height - edge {
                        24.0
                    } else {
                        0.0
                    };
                    let most = (self.geometry().height - self.view_height()).max(0.0);
                    let t = self.tab_mut();
                    t.scroll = (t.scroll + by).clamp(0.0, most);
                }
            }
            Drag::Leave => self.drop_on = None,
            Drag::Ended => {
                self.drop_on = None;
                self.dragging.clear();
            }
            Drag::Drop {
                x, y, uris, action, ..
            } => {
                self.drop_on = None;
                let paths = uri::parse_list(&uris);
                let p = Point::new(x, y);
                let Some((_, place)) = self.spot(p) else {
                    // A free part of the side bar takes folders as pins.
                    if self.side_at.contains(p) {
                        for dir in paths.into_iter().filter(|d| d.is_dir()) {
                            self.queued.push(Task::done(Msg::Pin(dir)));
                        }
                    }
                    return Task::none();
                };
                return self.drop_files(&place, paths, action);
            }
        }
        Task::none()
    }

    fn drop_files(&mut self, place: &Place, paths: Vec<PathBuf>, action: Action) -> Task<Msg> {
        if paths.is_empty() {
            return Task::none();
        }
        match place {
            Place::Trash => self.run_op(Op::Trash(paths), Kind::New),
            Place::Folder(dest) => {
                if paths.iter().any(|s| dest.starts_with(s)) {
                    return Task::none();
                }
                let dest = dest.clone();
                let op = match action {
                    Action::Move => {
                        // Already there: nothing to move.
                        if paths.iter().all(|s| s.parent() == Some(&*dest)) {
                            return Task::none();
                        }
                        Op::Move {
                            sources: paths,
                            dest,
                        }
                    }
                    Action::Copy => Op::Copy {
                        sources: paths,
                        dest,
                    },
                };
                self.run_op(op, Kind::New)
            }
            _ => Task::none(),
        }
    }
}
