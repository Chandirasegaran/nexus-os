use super::{Fx, Msg, State as Shared, tell_compositor, time_row, times};
use crate::arrange::{self, Rect};
use crate::rows::{Control, Group, Row, Screen, Value, group};
use iced::Task;
use nexus_ipc::{OutputInfo, OutputSetting, Request};
use nexus_system::{
    power,
    screens::{self, Layout, Mode, Monitor, Projection, Store, UNDO, Undo},
};
use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

const SCALES: [u32; 9] = [100, 125, 150, 175, 200, 225, 250, 275, 300];
const ORIENTATIONS: [(&str, &str); 4] = [
    ("normal", "Landscape"),
    ("90", "Portrait"),
    ("180", "Landscape upside down"),
    ("270", "Portrait other way"),
];
/// The warmest and mildest night light, in kelvin.
const WARM: (u32, u32) = (2500, 6000);

#[derive(Default)]
pub struct State {
    pub outputs: Vec<OutputInfo>,
    selected: usize,
    undo: Undo,
    /// Ends the count down once the question is answered.
    answered: Arc<AtomicBool>,
}

impl State {
    pub fn left(&self) -> Option<u64> {
        let left = self
            .undo
            .deadline()?
            .saturating_duration_since(Instant::now());
        Some(left.as_secs_f64().ceil() as u64)
    }

    /// The lit screens that show the desktop, as arranged.
    fn lit(&self) -> Vec<&OutputInfo> {
        self.outputs.iter().filter(|o| o.shows_desktop()).collect()
    }

    fn chosen(&self) -> Option<&OutputInfo> {
        let lit = numbered(self);
        lit.get(self.selected.min(lit.len().saturating_sub(1)))
            .copied()
    }
}

fn monitors(outputs: &[OutputInfo]) -> Vec<Monitor> {
    let mode = |m: &nexus_ipc::Mode| Mode {
        width: m.width,
        height: m.height,
        refresh: m.refresh,
    };
    outputs
        .iter()
        .map(|o| Monitor {
            name: o.name.clone(),
            identity: [&o.make, &o.model, &o.serial]
                .iter()
                .filter(|s| !s.is_empty())
                .map(|s| s.as_str())
                .collect::<Vec<_>>()
                .join(" "),
            enabled: o.enabled,
            x: o.rect.x,
            y: o.rect.y,
            scale: o.scale,
            mode: o.mode.as_ref().map(mode),
            modes: o.modes.iter().map(mode).collect(),
            mirror_of: o.mirror_of.clone(),
            transform: o.transform.clone(),
            primary: o.primary,
            hdr: o.hdr.on,
            sdr_nits: (o.hdr.sdr_nits > 0).then_some(o.hdr.sdr_nits),
        })
        .collect()
}

fn request(layout: &Layout) -> Request {
    Request::ConfigureOutputs {
        outputs: layout
            .iter()
            .map(|s| OutputSetting {
                name: s.name.clone(),
                enabled: s.enabled,
                x: s.x,
                y: s.y,
                scale: s.scale,
                mode: s.mode.map(|m| nexus_ipc::Mode {
                    width: m.width,
                    height: m.height,
                    refresh: m.refresh,
                }),
                mirror_of: s.mirror_of.clone(),
                transform: Some(s.transform.clone()),
                primary: s.primary,
                hdr: s.hdr,
                sdr_nits: s.sdr_nits,
            })
            .collect(),
    }
}

/// The lit screens in the order they are numbered: by name, so that the
/// numbers stay when the main screen changes.
fn numbered(s: &State) -> Vec<&OutputInfo> {
    let mut lit = s.lit();
    lit.sort_by_key(|o| o.name.to_lowercase());
    lit
}

fn rects(s: &State) -> Vec<Rect> {
    numbered(s)
        .iter()
        .map(|o| Rect::new(o.rect.x, o.rect.y, o.rect.w, o.rect.h))
        .collect()
}

pub fn enter(s: &mut Shared, fx: &mut Fx) {
    // The picture of the screens shows their wallpapers.
    super::personalize::enter(s, fx);
    s.power(fx).send(power::Command::DetectMonitors);
}

fn size(m: &nexus_ipc::Mode) -> (i32, i32) {
    (m.width, m.height)
}

fn sizes(o: &OutputInfo) -> Vec<(i32, i32)> {
    let mut all: Vec<(i32, i32)> = o.modes.iter().map(size).collect();
    all.sort_by_key(|s| std::cmp::Reverse((s.0 * s.1, s.0)));
    all.dedup();
    all
}

/// Refresh rates of the current resolution, in thousandths of a hertz.
fn rates(o: &OutputInfo) -> Vec<i32> {
    let Some(now) = o.mode else {
        return Vec::new();
    };
    let mut all: Vec<i32> = o
        .modes
        .iter()
        .filter(|m| size(m) == size(&now))
        .map(|m| m.refresh)
        .collect();
    all.sort_by_key(|r| std::cmp::Reverse(*r));
    all.dedup();
    all
}

fn strength(kelvin: u32) -> u32 {
    let k = kelvin.clamp(WARM.0, WARM.1);
    (WARM.1 - k) * 100 / (WARM.1 - WARM.0)
}

fn kelvin(strength: u32) -> u32 {
    WARM.1 - strength.min(100) * (WARM.1 - WARM.0) / 100
}

pub fn groups(s: &Shared) -> Vec<Group> {
    let d = &s.display;
    let lit = d.lit();
    let mut screens_group = Vec::new();
    let selected = d.selected.min(lit.len().saturating_sub(1));
    if lit.len() > 1 {
        let screens = numbered(d)
            .iter()
            .map(|o| Screen {
                name: o.name.clone(),
                x: o.rect.x,
                y: o.rect.y,
                w: o.rect.w,
                h: o.rect.h,
                picture: super::personalize::small(s, &o.name),
            })
            .collect();
        screens_group.push(
            Row::new(
                "arrange",
                "Arrange screens",
                Control::Layout { screens, selected },
            )
            .help("Drag a screen to where it stands. Arrow keys move it, with Shift finely."),
        );
        screens_group.push(Row::list(
            "main-screen",
            "Main screen",
            numbered(d)
                .iter()
                .enumerate()
                .map(|(i, o)| format!("{}  {}", i + 1, o.name))
                .collect(),
            // The first in the desktop's list is the main one.
            numbered(d).iter().position(|o| o.name == lit[0].name),
        ));
        screens_group.push(
            Row::new(
                "identify",
                "Which screen is which",
                Control::Buttons(vec!["Identify".to_owned()]),
            )
            .help("Shows each number large on its screen."),
        );
    }
    if d.outputs.len() > 1 {
        let now = screens::projection_of(&monitors(&d.outputs));
        let at = [
            Projection::ThisOnly,
            Projection::Duplicate,
            Projection::Extend,
            Projection::SecondOnly,
        ]
        .iter()
        .position(|p| Some(*p) == now);
        screens_group.push(Row::list(
            "projection",
            "Projection",
            [
                "This screen only",
                "Duplicate",
                "Extend",
                "Second screen only",
            ]
            .map(str::to_owned)
            .to_vec(),
            at,
        ));
    }

    let mut one = Vec::new();
    if let Some(o) = d.chosen() {
        let all = sizes(o);
        if !all.is_empty() {
            let at = o.mode.and_then(|m| all.iter().position(|s| *s == size(&m)));
            one.push(Row::list(
                "resolution",
                "Resolution",
                all.iter()
                    .map(|(w, h)| format!("{w} \u{00d7} {h}"))
                    .collect(),
                at,
            ));
        }
        let rates = rates(o);
        if !rates.is_empty() && rates.iter().any(|r| *r > 0) {
            let at = o
                .mode
                .and_then(|m| rates.iter().position(|r| *r == m.refresh));
            one.push(Row::list(
                "rate",
                "Refresh rate",
                rates
                    .iter()
                    .map(|r| format!("{:.0} Hz", f64::from(*r) / 1000.0))
                    .collect(),
                at,
            ));
        }
        let percent = (o.scale * 100.0).round() as u32;
        one.push(
            Row::list(
                "scale",
                "Scale",
                SCALES.iter().map(|s| format!("{s} %")).collect(),
                SCALES.iter().position(|v| *v == percent),
            )
            .help("Size of text and everything else."),
        );
        one.push(Row::list(
            "orientation",
            "Orientation",
            ORIENTATIONS
                .iter()
                .map(|(_, label)| (*label).to_owned())
                .collect(),
            ORIENTATIONS.iter().position(|(t, _)| *t == o.transform),
        ));
        match &o.hdr.refusal {
            // A monitor without HDR has no switch at all.
            _ if !o.hdr.reported => {}
            None => {
                one.push(
                    Row::toggle("hdr", "HDR", o.hdr.on)
                        .help("Normal apps look the same; only HDR videos and games get brighter lights. Restart Firefox after switching."),
                );
                if o.hdr.on {
                    one.push(
                        Row::slider("hdr-brightness", "SDR brightness", o.hdr.sdr_nits, 80, 480, 10, " nits")
                            .help("How bright normal apps are while HDR is on."),
                    );
                }
            }
            // The monitor could, something else cannot.
            Some(why) => one.push(Row::info("hdr", "HDR", why.clone())),
        }
    }

    let mut light = Vec::new();
    if let Some(power) = &s.power {
        let state = power.state();
        if let Some(percent) = state.brightness {
            light.push(Row::slider(
                "brightness",
                "Brightness",
                u32::from(percent),
                1,
                100,
                5,
                " %",
            ));
        }
        for m in &state.external {
            if let Some(percent) = m.percent {
                light.push(Row::slider(
                    format!("brightness:{}", m.display),
                    format!("Brightness of {}", m.name),
                    u32::from(percent),
                    0,
                    100,
                    5,
                    " %",
                ));
            }
        }
    }
    let n = &s.settings().night_light;
    light.push(
        Row::toggle("night-light", "Night light", n.on)
            .help("Warmer colours, easier on the eyes in the evening."),
    );
    light.push(Row::slider(
        "night-strength",
        "Night light strength",
        strength(n.temperature),
        0,
        100,
        5,
        " %",
    ));
    light.push(Row::toggle(
        "night-schedule",
        "Night light on a schedule",
        n.scheduled,
    ));
    if n.scheduled {
        light.push(time_row("night-from", "From", &n.from));
        light.push(time_row("night-to", "To", &n.to));
    }
    let title = d
        .chosen()
        .filter(|_| lit.len() > 1)
        .map_or_else(|| "Screen".to_owned(), |o| o.name.clone());
    vec![
        group("Screens", screens_group),
        group(title, one),
        group("Light", light),
    ]
}

/// Try a layout; it goes back by itself unless kept.
fn apply(s: &mut Shared, wanted: Layout, fx: &mut Fx) {
    let now = monitors(&s.display.outputs);
    if wanted.is_empty() || wanted == screens::current(&now) {
        return;
    }
    let pending = s.display.undo.deadline().is_some();
    let layout = s.display.undo.apply(&now, wanted, Instant::now());
    if let Some(why) = tell_compositor(&request(&layout)) {
        s.display.undo = Undo::default();
        fx.say(format!("The screen did not take it: {why}"));
        return;
    }
    if !pending {
        s.display.answered = Arc::default();
        fx.task(tick_task(s.display.answered.clone()));
    }
}

/// One message a second until the change is past undoing.
fn tick_task(answered: Arc<AtomicBool>) -> Task<Msg> {
    let (tx, rx) = async_channel::unbounded();
    std::thread::spawn(move || {
        for _ in 0..=UNDO.as_secs() + 1 {
            std::thread::sleep(Duration::from_secs(1));
            if answered.load(Ordering::Relaxed) || tx.send_blocking(()).is_err() {
                return;
            }
        }
    });
    Task::run(rx, |()| Msg::Tick)
}

pub fn tick(s: &mut Shared, fx: &mut Fx) {
    if let Some(back) = s.display.undo.expire(Instant::now()) {
        tell_compositor(&request(&back));
        fx.say("Gone back to the old screen settings");
    }
}

pub fn keep(s: &mut Shared, keep: bool, fx: &mut Fx) {
    s.display.answered.store(true, Ordering::Relaxed);
    if keep {
        if let Some(layout) = s.display.undo.confirm() {
            // Read again: the desktop writes the same file.
            let mut store = Store::load(None);
            if let Err(e) = store.put(&monitors(&s.display.outputs), layout) {
                fx.say(format!("Not remembered: {e}"));
            }
        }
    } else if let Some(back) = s.display.undo.revert() {
        tell_compositor(&request(&back));
    }
}

/// The layout with the chosen screen changed, the others moved along so that
/// none overlap or part.
fn changed(s: &State, change: impl FnOnce(&mut screens::Setting)) -> Option<Layout> {
    let name = s.chosen()?.name.clone();
    let list = monitors(&s.outputs);
    let mut layout = screens::current(&list);
    let at = layout.iter().position(|l| l.name == name)?;
    let size = |l: &screens::Setting| {
        let (mut w, mut h) = l.mode.map_or((0, 0), |m| (m.width, m.height));
        if matches!(l.transform.as_str(), "90" | "270") {
            (w, h) = (h, w);
        }
        let scaled = |v: i32| (f64::from(v) / l.scale.max(1.0)).round() as i32;
        (scaled(w), scaled(h))
    };
    let before = size(&layout[at]);
    change(&mut layout[at]);
    let after = size(&layout[at]);
    // Those beyond it move along by what it grew, and then all must touch.
    let (x, y) = (layout[at].x + before.0, layout[at].y + before.1);
    let shown: Vec<usize> = (0..layout.len())
        .filter(|&i| layout[i].enabled && layout[i].mirror_of.is_none())
        .collect();
    let new: Vec<Rect> = shown
        .iter()
        .map(|&i| {
            let l = &layout[i];
            let (w, h) = size(l);
            let dx = if l.x >= x { after.0 - before.0 } else { 0 };
            let dy = if l.y >= y { after.1 - before.1 } else { 0 };
            Rect::new(l.x + dx, l.y + dy, w, h)
        })
        .collect();
    if let Some(keep) = shown.iter().position(|&i| i == at) {
        for (&i, r) in shown.iter().zip(arrange::tidy(&new, keep)) {
            (layout[i].x, layout[i].y) = (r.x, r.y);
        }
    }
    Some(layout)
}

/// The present layout with the screens standing at `places`.
fn placed(s: &State, places: &[Rect]) -> Layout {
    let mut layout = screens::current(&monitors(&s.outputs));
    for (o, r) in numbered(s).iter().zip(places) {
        if let Some(l) = layout.iter_mut().find(|l| l.name == o.name) {
            (l.x, l.y) = (r.x, r.y);
        }
    }
    layout
}

/// A change that cannot lose anyone their picture: done and kept at once.
fn keep_at_once(s: &mut Shared, layout: Layout, fx: &mut Fx) {
    // While another change waits to be kept, this one waits with it.
    if s.display.undo.deadline().is_some() {
        return apply(s, layout, fx);
    }
    let now = monitors(&s.display.outputs);
    if layout == screens::current(&now) {
        return;
    }
    if let Some(why) = tell_compositor(&request(&layout)) {
        fx.say(format!("The screen did not take it: {why}"));
    } else if let Err(e) = Store::load(None).put(&now, layout) {
        fx.say(format!("Not remembered: {e}"));
    }
}

pub fn act(s: &mut Shared, id: &str, value: Value, fx: &mut Fx) {
    let pick = match value {
        Value::Pick(i) | Value::Press(i) => i,
        _ => 0,
    };
    let wanted = match (id, value) {
        ("arrange", Value::Pick(i)) => {
            s.display.selected = i;
            None
        }
        ("arrange", Value::Dropped(i, x, y)) => {
            let mut now = rects(&s.display);
            if let Some(r) = now.get_mut(i) {
                (r.x, r.y) = (x, y);
                let layout = placed(&s.display, &arrange::settle(&now, i));
                keep_at_once(s, layout, fx);
            }
            None
        }
        ("arrange", Value::Nudge(dx, dy)) => {
            let now = rects(&s.display);
            let at = s.display.selected.min(now.len().saturating_sub(1));
            let layout = placed(&s.display, &arrange::nudge(&now, at, (dx, dy)));
            keep_at_once(s, layout, fx);
            None
        }
        ("main-screen", _) => {
            if let Some(name) = numbered(&s.display).get(pick).map(|o| o.name.clone()) {
                let mut layout = screens::current(&monitors(&s.display.outputs));
                for l in &mut layout {
                    l.primary = l.name == name;
                }
                keep_at_once(s, layout, fx);
            }
            None
        }
        ("identify", _) => {
            if let Some(why) = tell_compositor(&Request::Identify) {
                fx.say(format!("The screens cannot show their numbers: {why}"));
            }
            None
        }
        ("projection", _) => {
            let p = [
                Projection::ThisOnly,
                Projection::Duplicate,
                Projection::Extend,
                Projection::SecondOnly,
            ][pick.min(3)];
            Some(screens::arrange(&monitors(&s.display.outputs), p))
        }
        ("resolution", _) => s.display.chosen().and_then(|o| {
            let (w, h) = *sizes(o).get(pick)?;
            let best = o
                .modes
                .iter()
                .filter(|m| size(m) == (w, h))
                .max_by_key(|m| m.refresh)?;
            let mode = Mode {
                width: w,
                height: h,
                refresh: best.refresh,
            };
            changed(&s.display, |l| l.mode = Some(mode))
        }),
        ("rate", _) => s.display.chosen().and_then(|o| {
            let refresh = *rates(o).get(pick)?;
            changed(&s.display, |l| {
                if let Some(m) = &mut l.mode {
                    m.refresh = refresh;
                }
            })
        }),
        ("scale", _) => SCALES
            .get(pick)
            .and_then(|v| changed(&s.display, |l| l.scale = f64::from(*v) / 100.0)),
        ("orientation", _) => ORIENTATIONS
            .get(pick)
            .and_then(|(t, _)| changed(&s.display, |l| l.transform = (*t).to_owned())),
        ("hdr", _) => {
            let on = s.display.chosen().is_some_and(|o| o.hdr.on);
            changed(&s.display, |l| l.hdr = Some(!on))
        }
        // Nothing to lose the picture by: no question, kept at once.
        ("hdr-brightness", Value::Number(v)) => {
            if let Some(layout) = changed(&s.display, |l| l.sdr_nits = Some(v))
                && let Some(why) = tell_compositor(&request(&layout))
            {
                fx.say(format!("The screen did not take it: {why}"));
            } else if let Some(layout) = changed(&s.display, |l| l.sdr_nits = Some(v)) {
                let mut store = Store::load(None);
                if let Err(e) = store.put(&monitors(&s.display.outputs), layout) {
                    fx.say(format!("Not remembered: {e}"));
                }
            }
            None
        }
        ("brightness", Value::Number(v)) => {
            s.power(fx)
                .send(power::Command::SetBrightness { percent: v as u8 });
            None
        }
        ("night-light", _) => {
            s.save(fx, |set| set.night_light.on ^= true);
            None
        }
        ("night-strength", Value::Number(v)) => {
            s.save(fx, |set| set.night_light.temperature = kelvin(v));
            None
        }
        ("night-schedule", _) => {
            s.save(fx, |set| set.night_light.scheduled ^= true);
            None
        }
        ("night-from" | "night-to", _) => {
            if let Some(t) = times().get(pick).cloned() {
                s.save(fx, |set| {
                    if id == "night-from" {
                        set.night_light.from = t;
                    } else {
                        set.night_light.to = t;
                    }
                });
            }
            None
        }
        (_, Value::Number(v)) => {
            if let Some(display) = id.strip_prefix("brightness:").and_then(|d| d.parse().ok()) {
                s.power(fx).send(power::Command::SetMonitorBrightness {
                    display,
                    percent: v as u8,
                });
            }
            None
        }
        _ => None,
    };
    if let Some(layout) = wanted {
        apply(s, layout, fx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn night_strength_and_kelvin_agree() {
        assert_eq!((strength(6000), strength(2500)), (0, 100));
        assert_eq!(kelvin(0), 6000);
        assert_eq!(kelvin(100), 2500);
    }

    #[test]
    fn changing_orientation_shifts_neighbouring_screens() {
        let state = State {
            outputs: vec![
                OutputInfo {
                    name: "eDP-1".into(),
                    enabled: true,
                    scale: 1.0,
                    mode: Some(nexus_ipc::Mode {
                        width: 1920,
                        height: 1080,
                        refresh: 60_000,
                    }),
                    rect: nexus_ipc::Rect {
                        x: 0,
                        y: 0,
                        w: 1920,
                        h: 1080,
                    },
                    ..OutputInfo::default()
                },
                OutputInfo {
                    name: "HDMI-A-1".into(),
                    enabled: true,
                    scale: 1.0,
                    mode: Some(nexus_ipc::Mode {
                        width: 1280,
                        height: 800,
                        refresh: 60_000,
                    }),
                    rect: nexus_ipc::Rect {
                        x: 1920,
                        y: 0,
                        w: 1280,
                        h: 800,
                    },
                    ..OutputInfo::default()
                },
            ],
            ..State::default()
        };
        let layout = changed(&state, |l| l.transform = "90".into()).unwrap();
        assert_eq!(layout[0].transform, "90");
        assert_eq!(layout[1].x, 1080);
    }
}
