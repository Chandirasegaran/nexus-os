use super::{Fx, Msg, State as Shared, tell_compositor, time_row, times};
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
    pointer: (i32, i32),
    /// The screen held, and where it was taken.
    held: Option<(usize, (i32, i32))>,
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
        let lit = self.lit();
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
                hdr: s.hdr,
                sdr_nits: s.sdr_nits,
            })
            .collect(),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Side {
    Left,
    Right,
    Above,
    Below,
}

/// Put screen `moved` against one side of all the others, and the whole
/// arrangement back at the top left. Boxes are `(x, y, width, height)`.
fn place(boxes: &[(i32, i32, i32, i32)], moved: usize, side: Side) -> Vec<(i32, i32)> {
    let others = || {
        boxes
            .iter()
            .enumerate()
            .filter(move |(i, _)| *i != moved)
            .map(|(_, b)| *b)
    };
    let mut at: Vec<(i32, i32)> = boxes.iter().map(|b| (b.0, b.1)).collect();
    let (Some(left), Some(top)) = (others().map(|b| b.0).min(), others().map(|b| b.1).min()) else {
        return at;
    };
    let right = others().map(|b| b.0 + b.2).max().unwrap_or(left);
    let bottom = others().map(|b| b.1 + b.3).max().unwrap_or(top);
    let (w, h) = (boxes[moved].2, boxes[moved].3);
    at[moved] = match side {
        Side::Left => (left - w, top),
        Side::Right => (right, top),
        Side::Above => (left, top - h),
        Side::Below => (left, bottom),
    };
    let x = at.iter().map(|p| p.0).min().unwrap_or(0);
    let y = at.iter().map(|p| p.1).min().unwrap_or(0);
    at.into_iter().map(|p| (p.0 - x, p.1 - y)).collect()
}

/// The side of the others that a point is nearest to.
fn side_of(boxes: &[(i32, i32, i32, i32)], moved: usize, point: (i32, i32)) -> Side {
    let others: Vec<_> = boxes
        .iter()
        .enumerate()
        .filter(|(i, _)| *i != moved)
        .map(|(_, b)| *b)
        .collect();
    let left = others.iter().map(|b| b.0).min().unwrap_or(0);
    let top = others.iter().map(|b| b.1).min().unwrap_or(0);
    let right = others.iter().map(|b| b.0 + b.2).max().unwrap_or(1);
    let bottom = others.iter().map(|b| b.1 + b.3).max().unwrap_or(1);
    // How far from the middle, as a share of the size.
    let x = (point.0 - (left + right) / 2) as f32 / (right - left).max(1) as f32;
    let y = (point.1 - (top + bottom) / 2) as f32 / (bottom - top).max(1) as f32;
    match (x.abs() >= y.abs(), x < 0.0, y < 0.0) {
        (true, true, _) => Side::Left,
        (true, false, _) => Side::Right,
        (false, _, true) => Side::Above,
        (false, _, false) => Side::Below,
    }
}

fn boxes(s: &State) -> Vec<(i32, i32, i32, i32)> {
    s.lit()
        .iter()
        .map(|o| (o.rect.x, o.rect.y, o.rect.w, o.rect.h))
        .collect()
}

pub fn enter(s: &mut Shared, fx: &mut Fx) {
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
        let screens = lit
            .iter()
            .map(|o| Screen {
                name: o.name.clone(),
                x: o.rect.x,
                y: o.rect.y,
                w: o.rect.w,
                h: o.rect.h,
            })
            .collect();
        screens_group.push(
            Row::new(
                "arrange",
                "Arrange screens",
                Control::Layout { screens, selected },
            )
            .help("Drag a screen to where it stands."),
        );
        screens_group.push(Row::new(
            "arrange-move",
            "Move the chosen screen",
            Control::Buttons(
                ["Left", "Right", "Above", "Below"]
                    .map(str::to_owned)
                    .to_vec(),
            ),
        ));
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
                        .help("Brighter highlights and more colours for HDR video and games."),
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
    let width = |l: &screens::Setting| {
        l.mode.map_or(0, |m| {
            let w = if matches!(l.transform.as_str(), "90" | "270") {
                m.height
            } else {
                m.width
            };
            (f64::from(w) / l.scale.max(1.0)).round() as i32
        })
    };
    let before = width(&layout[at]);
    change(&mut layout[at]);
    let grown = width(&layout[at]) - before;
    let x = layout[at].x;
    for l in layout.iter_mut().filter(|l| l.x > x) {
        l.x += grown;
    }
    Some(layout)
}

fn moved(s: &State, side: Side) -> Option<Layout> {
    let name = s.chosen()?.name.clone();
    let lit: Vec<String> = s.lit().iter().map(|o| o.name.clone()).collect();
    let at = lit.iter().position(|n| *n == name)?;
    let places = place(&boxes(s), at, side);
    let mut layout = screens::current(&monitors(&s.outputs));
    for (n, p) in lit.iter().zip(places) {
        if let Some(l) = layout.iter_mut().find(|l| l.name == *n) {
            (l.x, l.y) = p;
        }
    }
    Some(layout)
}

pub fn act(s: &mut Shared, id: &str, value: Value, fx: &mut Fx) {
    let pick = match value {
        Value::Pick(i) | Value::Press(i) => i,
        _ => 0,
    };
    let wanted = match (id, value) {
        ("arrange", Value::Pick(i)) => {
            s.display.selected = i;
            s.display.held = Some((i, s.display.pointer));
            None
        }
        ("arrange", Value::Point(x, y)) => {
            s.display.pointer = (x, y);
            None
        }
        ("arrange", Value::Drop) => {
            let to = s.display.pointer;
            s.display.held.take().and_then(|(i, from)| {
                // A click only chooses.
                let dragged = (to.0 - from.0).abs() + (to.1 - from.1).abs() > 200;
                dragged
                    .then(|| moved(&s.display, side_of(&boxes(&s.display), i, to)))
                    .flatten()
            })
        }
        ("arrange-move", _) => {
            let side = [Side::Left, Side::Right, Side::Above, Side::Below][pick.min(3)];
            moved(&s.display, side)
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
    fn a_moved_screen_touches_the_others_from_that_side() {
        let two = [(0, 0, 1000, 600), (1000, 0, 800, 500)];
        assert_eq!(place(&two, 1, Side::Left), [(800, 0), (0, 0)]);
        assert_eq!(place(&two, 1, Side::Below), [(0, 0), (0, 600)]);
        assert_eq!(place(&two, 0, Side::Right), [(800, 0), (0, 0)]);
        assert_eq!(side_of(&two, 1, (-400, 300)), Side::Left);
        assert_eq!(side_of(&two, 1, (500, 900)), Side::Below);
        assert_eq!(place(&two[..1], 0, Side::Left), [(0, 0)]);
    }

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
