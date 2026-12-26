//! The form that an archive or AppImage is installed with, and that changes
//! an installed one: what it holds, its keyboard and its messages.

use crate::app::{Apps, Msg, Sheet};
use crate::chooser;
use crate::worker::{decode_file, off_or};
use iced::{
    Task,
    keyboard::{Key, key::Named},
    widget::{operation, scrollable::RelativeOffset},
};
use nexus_app::KeyPress;
use nexus_apps::user::{CATEGORIES, Choices, Home, Staged, Wrong};
use nexus_ui::icons::Picture;
use std::path::PathBuf;

pub const NAME: &str = "form-name";
pub const VERSION: &str = "form-version";
pub const COMMAND: &str = "form-command";
pub const SCROLL: &str = "form-scroll";
/// Pictures are decoded this large, for the big one at the top.
const SIDE: u32 = 128;

/// Where the keyboard can stop, from the top.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stop {
    Icons,
    ChoosePicture,
    Name,
    Version,
    Program,
    Category,
    Command,
    Cancel,
    Confirm,
}

#[derive(Debug, Clone)]
pub enum FormMsg {
    Name(String),
    Version(String),
    Command(String),
    Program(usize),
    Category(&'static str),
    Icon(usize),
    ChoosePicture,
    /// The picture kept with the others, for the sheet of this number.
    Chosen(u64, Result<Option<(PathBuf, Picture)>, String>),
}

#[derive(Debug, Clone)]
pub struct Form {
    pub staged: Box<Staged>,
    pub choices: Choices,
    /// One for each of `staged.icons`.
    pub pictures: Vec<Picture>,
    pub wrong: Wrong,
    /// Our file window is open.
    pub choosing: bool,
}

impl Form {
    /// Reads the pictures: not for the window's own thread.
    pub fn new(home: &Home, mut staged: Box<Staged>) -> Self {
        let files = staged.folder.join("files");
        let mut pictures = Vec::new();
        let mut kept = Vec::new();
        let mut icon = 0;
        for (i, rel) in staged.icons.iter().enumerate() {
            if let Some(p) = decode_file(&files.join(rel), SIDE) {
                if i == staged.icon {
                    icon = kept.len();
                }
                kept.push(rel.clone());
                pictures.push(p);
            }
        }
        staged.icons = kept;
        staged.icon = icon;
        let choices = staged.choices();
        let wrong = home.check(&staged, &choices);
        Self {
            staged,
            choices,
            pictures,
            wrong,
            choosing: false,
        }
    }

    pub fn stops(&self) -> Vec<Stop> {
        let mut all = Vec::new();
        if self.pictures.len() > 1 {
            all.push(Stop::Icons);
        }
        all.extend([Stop::ChoosePicture, Stop::Name, Stop::Version]);
        if self.staged.programs.len() > 1 {
            all.push(Stop::Program);
        }
        all.extend([Stop::Category, Stop::Command, Stop::Cancel]);
        if !self.wrong.any() {
            all.push(Stop::Confirm);
        }
        all
    }

    pub fn verb(&self) -> &'static str {
        if self.staged.editing {
            "Save"
        } else if self.staged.replaces.is_some() {
            "Replace"
        } else {
            "Install"
        }
    }
}

/// Where in the list the stop at `ring` is.
pub fn stop_at(form: &Form, ring: Option<usize>) -> Option<Stop> {
    ring.and_then(|i| form.stops().get(i).copied())
}

impl Apps {
    fn form(&mut self) -> Option<&mut Form> {
        match &mut self.sheet {
            Some(Sheet::User(form)) => Some(form),
            _ => None,
        }
    }

    /// The ring goes where the person is typing or clicking.
    fn ring_to(&mut self, stop: Stop) {
        if let Some(Sheet::User(form)) = &self.sheet {
            self.ring = form.stops().iter().position(|s| *s == stop);
        }
    }

    fn check_form(&mut self) {
        if let Some(Sheet::User(form)) = &mut self.sheet {
            form.wrong = self.home.check(&form.staged, &form.choices);
        }
    }

    pub fn form_msg(&mut self, message: FormMsg, cx: &mut nexus_app::Cx<Msg>) -> Task<Msg> {
        let stop = match &message {
            FormMsg::Name(_) => Stop::Name,
            FormMsg::Version(_) => Stop::Version,
            FormMsg::Command(_) => Stop::Command,
            FormMsg::Program(_) => Stop::Program,
            FormMsg::Category(_) => Stop::Category,
            FormMsg::Icon(_) => Stop::Icons,
            FormMsg::ChoosePicture => Stop::ChoosePicture,
            FormMsg::Chosen(..) => return self.chosen(message, cx),
        };
        let Some(form) = self.form() else {
            return Task::none();
        };
        let mut choose = None;
        match message {
            FormMsg::Name(v) => form.choices.name = v,
            FormMsg::Version(v) => form.choices.version = v,
            FormMsg::Command(v) => form.choices.command = v,
            FormMsg::Program(i) => form.choices.program = i,
            FormMsg::Category(c) => form.choices.category = c.to_owned(),
            FormMsg::Icon(i) => form.choices.icon = i,
            FormMsg::ChoosePicture if !form.choosing => {
                form.choosing = true;
                choose = Some((*form.staged).clone());
            }
            _ => {}
        }
        self.check_form();
        self.ring_to(stop);
        let Some(staged) = choose else {
            return Task::none();
        };
        let (home, seq) = (self.home.clone(), self.sheet_seq);
        off_or(
            Msg::Nothing,
            move || pick(&home, &staged),
            move |r| Msg::Form(FormMsg::Chosen(seq, r)),
        )
    }

    fn chosen(&mut self, message: FormMsg, cx: &mut nexus_app::Cx<Msg>) -> Task<Msg> {
        let FormMsg::Chosen(seq, result) = message else {
            return Task::none();
        };
        if seq != self.sheet_seq {
            return Task::none();
        }
        let Some(form) = self.form() else {
            return Task::none();
        };
        form.choosing = false;
        match result {
            Ok(Some((rel, picture))) => {
                if form.pictures.is_empty() {
                    // It had none: whatever is first now is a change.
                    form.staged.icon = usize::MAX;
                }
                form.choices.icon = form.pictures.len();
                form.staged.icons.push(rel);
                form.pictures.push(picture);
                self.ring_to(Stop::ChoosePicture);
            }
            Ok(None) => {}
            Err(e) => cx.toast(e),
        }
        Task::none()
    }

    /// The keys of the form. Escape and Ctrl go the usual way.
    pub fn form_key(&mut self, k: &KeyPress) -> Option<Task<Msg>> {
        let Some(Sheet::User(form)) = &self.sheet else {
            return None;
        };
        let Key::Named(named) = k.key else {
            return Some(Task::none());
        };
        let at = stop_at(form, self.ring);
        match named {
            Named::Tab => Some(self.step_form(k.modifiers.shift())),
            Named::ArrowUp | Named::ArrowLeft => Some(self.step_choice(at, true)),
            Named::ArrowDown | Named::ArrowRight => Some(self.step_choice(at, false)),
            Named::Enter | Named::Space => match (at, named) {
                (Some(Stop::Cancel), _) => Some(Task::done(Msg::Cancel)),
                (Some(Stop::ChoosePicture), _) => {
                    Some(Task::done(Msg::Form(FormMsg::ChoosePicture)))
                }
                (_, Named::Enter) => Some(Task::done(Msg::Confirm)),
                _ => Some(Task::none()),
            },
            Named::Escape => None,
            _ => Some(Task::none()),
        }
    }

    fn step_form(&mut self, back: bool) -> Task<Msg> {
        let Some(Sheet::User(form)) = &self.sheet else {
            return Task::none();
        };
        let stops = form.stops();
        let n = stops.len();
        let next = match self.ring {
            Some(i) => (i + if back { n - 1 } else { 1 }) % n,
            None if back => n - 1,
            None => 0,
        };
        self.ring = Some(next);
        let focus = match stops[next] {
            Stop::Name => NAME,
            Stop::Version => VERSION,
            Stop::Command => COMMAND,
            // Nothing has this name: the field that had the keyboard lets go.
            _ => "",
        };
        // Bring it into sight on a small screen.
        let y = match stops[next] {
            Stop::Icons | Stop::ChoosePicture => 0.0,
            Stop::Name => 0.2,
            Stop::Version => 0.35,
            Stop::Program => 0.5,
            Stop::Category => 0.75,
            _ => 1.0,
        };
        Task::batch([
            operation::focus(focus),
            operation::snap_to(SCROLL, RelativeOffset { x: 0.0, y }),
        ])
    }

    /// Arrows move within a group of choices.
    fn step_choice(&mut self, at: Option<Stop>, back: bool) -> Task<Msg> {
        let Some(form) = self.form() else {
            return Task::none();
        };
        let step = |i: usize, n: usize| {
            if back {
                i.saturating_sub(1)
            } else {
                (i + 1).min(n.saturating_sub(1))
            }
        };
        match at {
            Some(Stop::Icons) => {
                form.choices.icon = step(form.choices.icon, form.pictures.len());
            }
            Some(Stop::Program) => {
                form.choices.program = step(form.choices.program, form.staged.programs.len());
            }
            Some(Stop::Category) => {
                let i = CATEGORIES
                    .iter()
                    .position(|c| c.1 == form.choices.category)
                    .unwrap_or(0);
                form.choices.category = CATEGORIES[step(i, CATEGORIES.len())].1.to_owned();
            }
            _ => {}
        }
        Task::none()
    }
}

/// Ask for a picture and keep it with the others; blocks.
fn pick(home: &Home, staged: &Staged) -> Result<Option<(PathBuf, Picture)>, String> {
    let Some(file) = chooser::open("Choose a picture")
        .map_err(|_| "The file window could not be opened.".to_owned())?
    else {
        return Ok(None);
    };
    let rel = home.add_picture(staged, &file)?;
    let picture = decode_file(&staged.folder.join("files").join(&rel), SIDE)
        .ok_or("That is not a picture we can use.")?;
    Ok(Some((rel, picture)))
}
