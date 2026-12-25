use super::{Fx, Msg, time_row, times};
use crate::rows::{Control, Group, Row, Value, Wall, group};
use iced::{Task, widget::image};
use nexus_config::{Align, BarSize, Fit};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};

const ACCENTS: [(u32, &str); 12] = [
    (0xF4C430, "Pollen"),
    (0xFFAA5C, "Tangerine"),
    (0xFF9478, "Coral"),
    (0xF5A3C0, "Rose"),
    (0xE6A2E6, "Orchid"),
    (0xC9A9F2, "Lilac"),
    (0xA6B6FA, "Iris"),
    (0x7CC4E8, "Sky"),
    (0x70D4DA, "Lagoon"),
    (0x7FD8BE, "Mint"),
    (0xA5D67A, "Leaf"),
    (0xCBDA5C, "Lime"),
];

const NAMES: [(&str, &str); 4] = [
    ("confluence", "Confluence"),
    ("delta", "Delta"),
    ("passage", "Passage"),
    ("night-water", "Night water"),
];

const FITS: [(Fit, &str); 4] = [
    (Fit::Fill, "Fill"),
    (Fit::Fit, "Fit"),
    (Fit::Stretch, "Stretch"),
    (Fit::Center, "Centre"),
];

const START_SCREENS: [&str; 3] = ["follow", "black", "green"];

/// The most of the user's own pictures shown.
const OWN: usize = 12;

#[derive(Default)]
pub struct State {
    pub thumbs: BTreeMap<PathBuf, image::Handle>,
    builtin: Vec<image::Handle>,
    files: Vec<PathBuf>,
    /// 0 is every screen, then each by place.
    screen: usize,
}

fn handle(pixmap: &nexus_ui::wall::Pixmap) -> image::Handle {
    image::Handle::from_rgba(pixmap.width(), pixmap.height(), pixmap.data().to_vec())
}

fn pictures_in(dir: &Path) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut found: Vec<PathBuf> = entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| ["png", "jpg", "jpeg"].contains(&e.to_lowercase().as_str()))
        })
        .collect();
    found.sort();
    found.truncate(OWN);
    found
}

pub fn enter(s: &mut super::State, fx: &mut Fx) {
    let p = &mut s.personalize;
    if p.builtin.is_empty() {
        p.builtin = NAMES
            .iter()
            .filter_map(|(n, _)| nexus_ui::wall::draw(n, 240, 150))
            .map(|m| handle(&m))
            .collect();
    }
    p.files = std::env::var_os("HOME")
        .map(|h| pictures_in(&PathBuf::from(h).join("Pictures")))
        .unwrap_or_default();
    let mut wanted = p.files.clone();
    let current = PathBuf::from(&s.loaded.settings.wallpaper.picture);
    if current.is_absolute() && !wanted.contains(&current) {
        wanted.push(current);
    }
    wanted.retain(|f| !p.thumbs.contains_key(f));
    if wanted.is_empty() {
        return;
    }
    // Large photographs take a while: decoded away from the window.
    let (tx, rx) = async_channel::unbounded();
    std::thread::spawn(move || {
        for path in wanted {
            if let Ok(pixels) = nexus_ui::wall::picture(&path, 240, 150, Fit::Fill)
                && tx.send_blocking((path, handle(&pixels))).is_err()
            {
                return;
            }
        }
    });
    fx.task(Task::run(rx, |(p, h)| Msg::Thumb(p, h)));
}

/// The screen whose wallpaper is being chosen, by name; `None` for all.
fn chosen_screen(s: &super::State) -> Option<String> {
    let at = s.personalize.screen.checked_sub(1)?;
    s.display
        .outputs
        .iter()
        .filter(|o| o.shows_desktop())
        .nth(at)
        .map(|o| o.name.clone())
}

fn walls(s: &super::State) -> Vec<(String, Wall)> {
    let p = &s.personalize;
    let mut out: Vec<(String, Wall)> = NAMES
        .iter()
        .enumerate()
        .map(|(i, (id, name))| {
            let wall = Wall {
                name: (*name).to_owned(),
                picture: p.builtin.get(i).cloned(),
            };
            ((*id).to_owned(), wall)
        })
        .collect();
    let mut files = p.files.clone();
    let current = PathBuf::from(&s.settings().wallpaper.picture);
    if current.is_absolute() && !files.contains(&current) {
        files.push(current);
    }
    out.extend(files.into_iter().map(|f| {
        let wall = Wall {
            name: f
                .file_stem()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default(),
            picture: p.thumbs.get(&f).cloned(),
        };
        (f.to_string_lossy().into_owned(), wall)
    }));
    out
}

/// The wallpaper of one screen, small, for the picture of the screens.
pub fn small(s: &super::State, output: &str) -> Option<image::Handle> {
    let chosen = s.settings().wallpaper.for_output(output);
    match NAMES.iter().position(|n| n.0 == chosen) {
        Some(i) => s.personalize.builtin.get(i).cloned(),
        None => s.personalize.thumbs.get(Path::new(chosen)).cloned(),
    }
}

/// The wallpaper in use, small, for the preview.
pub fn preview(s: &super::State) -> Option<image::Handle> {
    let chosen = &s.settings().wallpaper.picture;
    match NAMES.iter().position(|n| n.0 == chosen) {
        Some(i) => s.personalize.builtin.get(i).cloned(),
        None => s.personalize.thumbs.get(Path::new(chosen)).cloned(),
    }
}

/// Its name as people read it.
pub fn wall_name(s: &super::State) -> String {
    let chosen = &s.settings().wallpaper.picture;
    NAMES.iter().find(|n| n.0 == chosen).map_or_else(
        || {
            Path::new(chosen)
                .file_stem()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default()
        },
        |n| n.1.to_owned(),
    )
}

pub fn groups(s: &super::State) -> Vec<Group> {
    let set = s.settings();
    let a = &set.appearance;
    let mut look = vec![
        Row::choice(
            "theme",
            "Dark mode",
            &["Dark", "Light"],
            usize::from(!a.dark),
        ),
        Row::toggle("theme-auto", "Dark mode by time", a.auto)
            .help("Light in the day, dark at night."),
    ];
    if a.auto {
        look.push(time_row("light-at", "Turn light at", &a.light_at));
        look.push(time_row("dark-at", "Turn dark at", &a.dark_at));
    }
    look.push(
        Row::toggle("accent-auto", "Accent colour from the wallpaper", a.accent_auto)
            .help("Follows when the wallpaper changes."),
    );
    look.push(Row::new(
        "accent",
        "Accent colour",
        Control::Swatches {
            colours: ACCENTS.to_vec(),
            selected: ACCENTS.iter().position(|c| c.0 == a.accent_rgb()),
        },
    ));
    look.push(
        Row::choice(
            "start-screen",
            "Start and shutdown screen",
            &["Accent colour", "Black", "Green"],
            START_SCREENS
                .iter()
                .position(|n| *n == a.start_screen)
                .unwrap_or(0),
        )
        .help("The colour behind the ring while the computer starts and stops."),
    );

    let mut wall = Vec::new();
    let screens: Vec<&str> = s
        .display
        .outputs
        .iter()
        .filter(|o| o.shows_desktop())
        .map(|o| o.name.as_str())
        .collect();
    if screens.len() > 1 {
        let mut options = vec!["All screens".to_owned()];
        options.extend(screens.iter().map(|n| (*n).to_owned()));
        wall.push(Row::list(
            "wallpaper-screen",
            "Choose for",
            options,
            Some(s.personalize.screen.min(screens.len())),
        ));
    }
    let shown = chosen_screen(s).map_or_else(
        || set.wallpaper.picture.clone(),
        |n| set.wallpaper.for_output(&n).to_owned(),
    );
    let items = walls(s);
    wall.push(Row::new(
        "wallpaper",
        "Wallpaper",
        Control::Walls {
            selected: items.iter().position(|w| w.0 == shown),
            items: items.into_iter().map(|w| w.1).collect(),
        },
    ));
    wall.push(
        Row::button("wallpaper-file", "Another picture", "Choose\u{2026}")
            .help("A PNG or JPEG file. Pictures in your Pictures folder show above."),
    );
    let fit = FITS
        .iter()
        .position(|f| f.0 == set.wallpaper.fit)
        .unwrap_or(0);
    let names: Vec<&str> = FITS.iter().map(|f| f.1).collect();
    wall.push(
        Row::choice("wallpaper-fit", "Picture fit", &names, fit)
            .help("For pictures of another shape than the screen."),
    );

    let t = &set.taskbar;
    let bar = vec![
        Row::choice(
            "taskbar-align",
            "Task bar icon position",
            &["Centre", "Left"],
            usize::from(t.align == Align::Left),
        ),
        Row::choice(
            "taskbar-size",
            "Task bar size",
            &["Small", "Medium", "Large"],
            match t.size {
                BarSize::Small => 0,
                BarSize::Medium => 1,
                BarSize::Large => 2,
            },
        ),
        Row::toggle(
            "taskbar-hide",
            "Hide the task bar automatically",
            t.auto_hide,
        ),
        Row::toggle("taskbar-labels", "Names of open apps", t.labels),
        Row::toggle("taskbar-search", "Search on the task bar", t.search_box),
        Row::toggle("taskbar-weather", "Weather on the task bar", t.weather),
        Row::toggle("taskbar-all", "Task bar on every screen", t.all_monitors),
        Row::toggle("start-recent", "Recent files in Start", set.start.recent),
    ];
    let top = vec![
        Row::toggle("top-bar", "Top bar", set.top_bar.show)
            .help("When off, the clock and status move to the task bar."),
        Row::toggle("clock-date", "Date beside the clock", set.clock.show_date),
        Row::toggle("motion", "Animations", !a.reduce_motion),
    ];
    let mut tray = vec![
        Row::toggle("tray", "Icons of running apps", set.tray.show)
            .help("For apps that go on without a window. An open app may need a restart to follow."),
    ];
    if set.tray.show {
        for program in &set.tray.order {
            let place = if set.tray.hidden.contains(program) {
                2
            } else {
                usize::from(set.tray.pinned.contains(program))
            };
            tray.push(Row::choice(
                format!("tray:{program}"),
                program.clone(),
                &["Automatic", "On the bar", "Behind the arrow"],
                place,
            ));
        }
    }
    vec![
        group("Look", look),
        group("Wallpaper", wall),
        group("Task bar and Start", bar),
        group("App icons", tray),
        group("Top bar and motion", top),
    ]
}

fn set_wallpaper(s: &mut super::State, fx: &mut Fx, choice: String) {
    let screen = chosen_screen(s);
    s.save(fx, |set| match screen {
        Some(name) => {
            set.wallpaper.outputs.insert(name, choice);
        }
        None => {
            set.wallpaper.picture = choice;
            set.wallpaper.outputs.clear();
        }
    });
}

pub fn act(s: &mut super::State, id: &str, value: Value, fx: &mut Fx) {
    let pick = match value {
        Value::Pick(i) => i,
        _ => 0,
    };
    match id {
        "theme" => s.save(fx, |set| set.appearance.dark = pick == 0),
        "theme-auto" => s.save(fx, |set| set.appearance.auto = !set.appearance.auto),
        "light-at" | "dark-at" => {
            if let Some(t) = times().get(pick).cloned() {
                s.save(fx, |set| {
                    if id == "light-at" {
                        set.appearance.light_at = t;
                    } else {
                        set.appearance.dark_at = t;
                    }
                });
            }
        }
        "accent" => {
            if let Some((rgb, _)) = ACCENTS.get(pick) {
                s.save(fx, |set| {
                    set.appearance.accent = format!("#{rgb:06X}");
                    set.appearance.accent_auto = false;
                });
            }
        }
        "accent-auto" => s.save(fx, |set| set.appearance.accent_auto ^= true),
        "start-screen" => {
            if let Some(name) = START_SCREENS.get(pick) {
                s.save(fx, |set| set.appearance.start_screen = (*name).into());
            }
        }
        "wallpaper-screen" => s.personalize.screen = pick,
        "wallpaper" => {
            if let Some((choice, _)) = walls(s).into_iter().nth(pick) {
                set_wallpaper(s, fx, choice);
            }
        }
        "wallpaper-file" => {
            // Our own file window, through the portal; it blocks, so beside.
            let (tx, rx) = async_channel::bounded(1);
            std::thread::spawn(move || {
                let got = crate::chooser::open("Choose a picture", false, false);
                let got = got.map_err(|e| e.to_string());
                let _ = tx.send_blocking(got);
            });
            fx.task(Task::run(rx, Msg::Picture));
        }
        "wallpaper-fit" => {
            if let Some((fit, _)) = FITS.get(pick) {
                s.save(fx, |set| set.wallpaper.fit = *fit);
            }
        }
        "tray" => s.save(fx, |set| set.tray.show ^= true),
        _ if id.starts_with("tray:") => {
            let program = id["tray:".len()..].to_owned();
            s.save(fx, |set| {
                let t = &mut set.tray;
                t.pinned.retain(|p| *p != program);
                t.hidden.retain(|p| *p != program);
                match pick {
                    1 => t.pinned.push(program),
                    2 => t.hidden.push(program),
                    _ => {}
                }
            });
        }
        "taskbar-align" => s.save(fx, |set| {
            set.taskbar.align = if pick == 1 {
                Align::Left
            } else {
                Align::Center
            };
        }),
        "taskbar-size" => s.save(fx, |set| {
            set.taskbar.size = [BarSize::Small, BarSize::Medium, BarSize::Large][pick.min(2)];
        }),
        "taskbar-hide" => s.save(fx, |set| set.taskbar.auto_hide ^= true),
        "taskbar-labels" => s.save(fx, |set| set.taskbar.labels ^= true),
        "taskbar-search" => s.save(fx, |set| set.taskbar.search_box ^= true),
        "taskbar-weather" => s.save(fx, |set| set.taskbar.weather ^= true),
        "taskbar-all" => s.save(fx, |set| set.taskbar.all_monitors ^= true),
        "start-recent" => s.save(fx, |set| set.start.recent ^= true),
        "top-bar" => s.save(fx, |set| set.top_bar.show ^= true),
        "clock-date" => s.save(fx, |set| set.clock.show_date ^= true),
        "motion" => s.save(fx, |set| set.appearance.reduce_motion ^= true),
        _ => {}
    }
}

/// What the file window said: a picture, nothing, or that it did not open.
pub fn picked(s: &mut super::State, got: Result<Vec<PathBuf>, String>, fx: &mut Fx) {
    let done = match got {
        Ok(files) => files
            .into_iter()
            .next()
            .map_or(Ok(()), |path| use_picture(s, path, fx)),
        Err(e) => Err(format!("The file window did not open: {e}")),
    };
    if let Err(why) = done {
        fx.say(why);
    }
}

fn use_picture(s: &mut super::State, path: PathBuf, fx: &mut Fx) -> Result<(), String> {
    let pixels = nexus_ui::wall::picture(&path, 240, 150, Fit::Fill)
        .map_err(|_| "Not a PNG or JPEG picture.".to_owned())?;
    s.personalize.thumbs.insert(path.clone(), handle(&pixels));
    set_wallpaper(s, fx, path.to_string_lossy().into_owned());
    Ok(())
}
