//! Pure touch routing: screen selection, rotated coordinate mapping, one-finger
//! edge swipes, and three/four-finger gestures. No Smithay types live here so
//! every rule is unit-tested directly.

use std::time::Duration;

/// Distance from a screen edge where a one-finger swipe may begin.
pub const EDGE_MARGIN: f64 = 12.0;
/// Movement before an edge touch decides between a swipe and a tap.
pub const EDGE_SLOP: f64 = 16.0;
/// Time from the first finger within which a third finger starts a swipe.
pub const MULTI_FINGER_WINDOW: Duration = Duration::from_millis(300);

pub type RectI = (i32, i32, i32, i32);

/// Whether an output name is a built-in laptop or tablet panel.
pub fn is_internal(name: &str) -> bool {
    ["eDP", "LVDS", "DSI"]
        .iter()
        .any(|prefix| name.starts_with(prefix))
}

/// Which output an absolute touch or pen belongs to: what libinput names,
/// else the built-in panel, else the first output.
pub fn pick_screen(bound: Option<&str>, screens: &[&str]) -> Option<usize> {
    if let Some(target) = bound
        && let Some(i) = screens.iter().position(|name| *name == target)
    {
        return Some(i);
    }
    screens
        .iter()
        .position(|name| is_internal(name))
        .or_else(|| (!screens.is_empty()).then_some(0))
}

/// Screen rotation in 90-degree steps.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Turn {
    #[default]
    Normal,
    R90,
    R180,
    R270,
}

impl Turn {
    pub fn parse(name: &str) -> Option<Self> {
        match name {
            "normal" => Some(Self::Normal),
            "90" => Some(Self::R90),
            "180" => Some(Self::R180),
            "270" => Some(Self::R270),
            _ => None,
        }
    }

    pub fn map_unit(self, u: f64, v: f64) -> (f64, f64) {
        match self {
            Self::Normal => (u, v),
            Self::R90 => (1.0 - v, u),
            Self::R180 => (1.0 - u, 1.0 - v),
            Self::R270 => (v, 1.0 - u),
        }
    }
}

/// Map normalized `[0, 1]` device coordinates onto an output's desktop
/// rectangle `(x, y, w, h)` (already placed, scaled, and turned).
pub fn map_position(u: f64, v: f64, rect: RectI, turn: Turn) -> (f64, f64) {
    let clamp01 = |c: f64| if c.is_finite() { c.clamp(0.0, 1.0) } else { 0.0 };
    let (tu, tv) = turn.map_unit(clamp01(u), clamp01(v));
    (
        f64::from(rect.0) + tu * f64::from(rect.2.max(0)),
        f64::from(rect.1) + tv * f64::from(rect.3.max(0)),
    )
}

/// Keep a mapped position strictly inside `[x, x + w) x [y, y + h)` so
/// screen hit-testing finds the intended screen even at `u = 1.0`.
pub fn clamp_inside((x, y): (f64, f64), rect: RectI) -> (f64, f64) {
    let max_x = f64::from(rect.0) + (f64::from(rect.2) - 1e-3).max(0.0);
    let max_y = f64::from(rect.1) + (f64::from(rect.3) - 1e-3).max(0.0);
    (
        x.clamp(f64::from(rect.0), max_x),
        y.clamp(f64::from(rect.1), max_y),
    )
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Edge {
    Left,
    Right,
    Bottom,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
struct EdgesNear {
    left: bool,
    right: bool,
    bottom: bool,
}

impl EdgesNear {
    fn any(self) -> bool {
        self.left || self.right || self.bottom
    }
}

fn near_edges((x, y): (f64, f64), rect: RectI, osk_open: bool) -> EdgesNear {
    let (rx, ry, rw, rh) = (
        f64::from(rect.0),
        f64::from(rect.1),
        f64::from(rect.2),
        f64::from(rect.3),
    );
    if rw <= 0.0 || rh <= 0.0 {
        return EdgesNear::default();
    }
    EdgesNear {
        left: (x - rx) >= -1.0 && (x - rx) <= EDGE_MARGIN,
        right: (rx + rw - x) >= -1.0 && (rx + rw - x) <= EDGE_MARGIN,
        bottom: !osk_open && (ry + rh - y) >= -1.0 && (ry + rh - y) <= EDGE_MARGIN,
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TouchContext {
    pub screen_rect: RectI,
    pub guarded: bool,
    pub fullscreen: bool,
    pub osk_open: bool,
    pub edge_swipes: bool,
    pub gestures_enabled: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub enum TouchAction {
    Down {
        slot: i32,
        x: f64,
        y: f64,
        time: u32,
    },
    Motion {
        slot: i32,
        x: f64,
        y: f64,
        time: u32,
    },
    Up {
        slot: i32,
        time: u32,
    },
    Frame,
    CancelClient,
    SwipeBegin {
        fingers: u32,
        screen_at: (f64, f64),
        time: u32,
    },
    SwipeUpdate {
        dx: f64,
        dy: f64,
        time: u32,
    },
    SwipeEnd {
        cancelled: bool,
        time: u32,
    },
    EdgeSwipe {
        edge: Edge,
        screen_at: (f64, f64),
    },
}

#[derive(Debug, Clone, Copy)]
struct Finger {
    slot: i32,
    x: f64,
    y: f64,
}

#[derive(Debug, Clone, Copy, Default)]
enum Mode {
    #[default]
    Normal,
    EdgePending {
        slot: i32,
        start: (f64, f64),
        last: (f64, f64),
        down_time: u32,
        edges: EdgesNear,
    },
    EdgeSwiped,
    MultiSwipe {
        last_centroid: (f64, f64),
    },
    Ignored,
}

/// Decides whether touches go to a program, become a one-finger edge swipe,
/// or drive three/four-finger workspace/overview gestures.
#[derive(Debug, Default)]
pub struct TouchRouter {
    fingers: Vec<Finger>,
    first_down: Option<Duration>,
    mode: Mode,
}

impl TouchRouter {
    pub fn reset(&mut self) {
        self.fingers.clear();
        self.first_down = None;
        self.mode = Mode::Normal;
    }

    pub fn is_holding(&self) -> bool {
        matches!(self.mode, Mode::EdgePending { .. })
    }

    pub fn is_suppressing(&self) -> bool {
        matches!(
            self.mode,
            Mode::EdgeSwiped | Mode::MultiSwipe { .. } | Mode::Ignored
        )
    }

    pub fn down(
        &mut self,
        slot: i32,
        x: f64,
        y: f64,
        now: Duration,
        time: u32,
        ctx: TouchContext,
    ) -> Vec<TouchAction> {
        if !x.is_finite() || !y.is_finite() {
            return Vec::new();
        }
        if let Some(existing) = self.fingers.iter_mut().find(|f| f.slot == slot) {
            existing.x = x;
            existing.y = y;
            return Vec::new();
        }
        self.fingers.push(Finger { slot, x, y });
        if self.fingers.len() == 1 {
            self.first_down = Some(now);
            return self.first_finger_down(slot, x, y, time, ctx);
        }

        let mut out = self.flush_pending();
        match &mut self.mode {
            Mode::EdgeSwiped | Mode::Ignored => out,
            Mode::MultiSwipe { last_centroid } => {
                // Re-centre so adding the 4th finger does not jump the gesture.
                *last_centroid = centroid(&self.fingers);
                out
            }
            Mode::Normal => {
                let within_window = self
                    .first_down
                    .is_some_and(|t0| now.saturating_sub(t0) <= MULTI_FINGER_WINDOW);
                if self.fingers.len() == 3
                    && !ctx.guarded
                    && ctx.gestures_enabled
                    && within_window
                {
                    let c = centroid(&self.fingers);
                    self.mode = Mode::MultiSwipe { last_centroid: c };
                    out.push(TouchAction::CancelClient);
                    out.push(TouchAction::SwipeBegin {
                        fingers: 3,
                        screen_at: c,
                        time,
                    });
                } else {
                    out.push(TouchAction::Down { slot, x, y, time });
                }
                out
            }
            Mode::EdgePending { .. } => unreachable!("flushed above"),
        }
    }

    fn first_finger_down(
        &mut self,
        slot: i32,
        x: f64,
        y: f64,
        time: u32,
        ctx: TouchContext,
    ) -> Vec<TouchAction> {
        if !ctx.guarded && !ctx.fullscreen && ctx.edge_swipes {
            let edges = near_edges((x, y), ctx.screen_rect, ctx.osk_open);
            if edges.any() {
                self.mode = Mode::EdgePending {
                    slot,
                    start: (x, y),
                    last: (x, y),
                    down_time: time,
                    edges,
                };
                return Vec::new();
            }
        }
        self.mode = Mode::Normal;
        vec![TouchAction::Down { slot, x, y, time }]
    }

    fn flush_pending(&mut self) -> Vec<TouchAction> {
        let Mode::EdgePending {
            slot,
            start,
            last,
            down_time,
            ..
        } = self.mode
        else {
            return Vec::new();
        };
        self.mode = Mode::Normal;
        let mut out = vec![
            TouchAction::Down {
                slot,
                x: start.0,
                y: start.1,
                time: down_time,
            },
            TouchAction::Frame,
        ];
        if last != start {
            out.push(TouchAction::Motion {
                slot,
                x: last.0,
                y: last.1,
                time: down_time,
            });
            out.push(TouchAction::Frame);
        }
        out
    }

    pub fn motion(
        &mut self,
        slot: i32,
        x: f64,
        y: f64,
        time: u32,
        ctx: TouchContext,
    ) -> Vec<TouchAction> {
        if !x.is_finite() || !y.is_finite() {
            return Vec::new();
        }
        let Some(f) = self.fingers.iter_mut().find(|f| f.slot == slot) else {
            return Vec::new();
        };
        f.x = x;
        f.y = y;
        match &mut self.mode {
            Mode::Normal => vec![TouchAction::Motion { slot, x, y, time }],
            Mode::EdgePending {
                slot: pending_slot,
                start,
                last,
                down_time,
                edges,
            } if *pending_slot == slot => {
                *last = (x, y);
                let (dx, dy) = (x - start.0, y - start.1);
                if dx.hypot(dy) < EDGE_SLOP {
                    return Vec::new();
                }
                let allowed = !ctx.guarded && !ctx.fullscreen && ctx.edge_swipes;
                if allowed && let Some(edge) = inward_edge(*edges, dx, dy, ctx.osk_open) {
                    let screen_at = *start;
                    self.mode = Mode::EdgeSwiped;
                    return vec![TouchAction::EdgeSwipe { edge, screen_at }];
                }
                let (p_slot, start, down_time) = (*pending_slot, *start, *down_time);
                self.mode = Mode::Normal;
                vec![
                    TouchAction::Down {
                        slot: p_slot,
                        x: start.0,
                        y: start.1,
                        time: down_time,
                    },
                    TouchAction::Frame,
                    TouchAction::Motion { slot, x, y, time },
                ]
            }
            Mode::EdgePending { .. } | Mode::EdgeSwiped | Mode::Ignored => Vec::new(),
            Mode::MultiSwipe { last_centroid } => {
                let c = centroid(&self.fingers);
                let (dx, dy) = (c.0 - last_centroid.0, c.1 - last_centroid.1);
                *last_centroid = c;
                if dx != 0.0 || dy != 0.0 {
                    vec![TouchAction::SwipeUpdate { dx, dy, time }]
                } else {
                    Vec::new()
                }
            }
        }
    }

    pub fn up(&mut self, slot: i32, time: u32) -> Vec<TouchAction> {
        let Some(pos) = self.fingers.iter().position(|f| f.slot == slot) else {
            return Vec::new();
        };
        self.fingers.remove(pos);
        let empty = self.fingers.is_empty();
        let out = match self.mode {
            Mode::Normal => vec![TouchAction::Up { slot, time }],
            Mode::EdgePending {
                slot: pending_slot,
                start,
                last,
                down_time,
                ..
            } if pending_slot == slot => {
                let mut out = vec![
                    TouchAction::Down {
                        slot,
                        x: start.0,
                        y: start.1,
                        time: down_time,
                    },
                    TouchAction::Frame,
                ];
                if last != start {
                    out.push(TouchAction::Motion {
                        slot,
                        x: last.0,
                        y: last.1,
                        time,
                    });
                    out.push(TouchAction::Frame);
                }
                out.push(TouchAction::Up { slot, time });
                self.mode = Mode::Normal;
                out
            }
            Mode::MultiSwipe { .. } if self.fingers.len() < 3 => {
                self.mode = if empty { Mode::Normal } else { Mode::Ignored };
                vec![TouchAction::SwipeEnd {
                    cancelled: false,
                    time,
                }]
            }
            Mode::MultiSwipe { .. } => {
                // Re-centre when going from 4 fingers to 3.
                self.mode = Mode::MultiSwipe {
                    last_centroid: centroid(&self.fingers),
                };
                Vec::new()
            }
            Mode::EdgePending { .. } | Mode::EdgeSwiped | Mode::Ignored => Vec::new(),
        };
        if empty {
            self.first_down = None;
            self.mode = Mode::Normal;
        }
        out
    }

    pub fn cancel(&mut self, time: u32) -> Vec<TouchAction> {
        let was_multi = matches!(self.mode, Mode::MultiSwipe { .. });
        let was_client = matches!(self.mode, Mode::Normal) && !self.fingers.is_empty();
        self.reset();
        if was_multi {
            vec![TouchAction::SwipeEnd {
                cancelled: true,
                time,
            }]
        } else if was_client {
            vec![TouchAction::CancelClient]
        } else {
            Vec::new()
        }
    }
}

fn inward_edge(edges: EdgesNear, dx: f64, dy: f64, osk_open: bool) -> Option<Edge> {
    if edges.left && dx > 0.0 && dx >= dy.abs() {
        Some(Edge::Left)
    } else if edges.right && -dx > 0.0 && -dx >= dy.abs() {
        Some(Edge::Right)
    } else if edges.bottom && !osk_open && -dy > 0.0 && -dy >= dx.abs() {
        Some(Edge::Bottom)
    } else {
        None
    }
}

fn centroid(fingers: &[Finger]) -> (f64, f64) {
    let n = fingers.len().max(1) as f64;
    let (sx, sy) = fingers.iter().fold((0.0, 0.0), |a, f| (a.0 + f.x, a.1 + f.y));
    (sx / n, sy / n)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ctx() -> TouchContext {
        TouchContext {
            screen_rect: (0, 0, 1280, 800),
            guarded: false,
            fullscreen: false,
            osk_open: false,
            edge_swipes: true,
            gestures_enabled: true,
        }
    }

    fn ms(n: u64) -> Duration {
        Duration::from_millis(n)
    }

    #[test]
    fn picks_bound_output_then_builtin_then_first() {
        assert_eq!(pick_screen(Some("HDMI-A-1"), &["eDP-1", "HDMI-A-1"]), Some(1));
        assert_eq!(pick_screen(None, &["DP-1", "eDP-1"]), Some(1));
        assert_eq!(pick_screen(None, &["DP-1", "DSI-1"]), Some(1));
        assert_eq!(pick_screen(None, &["DP-1", "HDMI-A-1"]), Some(0));
        assert_eq!(pick_screen(Some("gone"), &["DP-1", "LVDS-1"]), Some(1));
        assert_eq!(pick_screen(None, &[]), None);
    }

    #[test]
    fn maps_position_on_turned_scaled_second_monitor() {
        // 1920x1080 panel at scale 1.5, turned 90 -> logical size 720x1280, at x=1280.
        let rect = (1280, 0, 720, 1280);
        let (x, y) = map_position(0.25, 0.5, rect, Turn::R90);
        assert!((x - (1280.0 + 360.0)).abs() < 1e-6);
        assert!((y - 320.0).abs() < 1e-6);
        let (x, y) = map_position(0.25, 0.5, rect, Turn::R270);
        assert!((x - (1280.0 + 360.0)).abs() < 1e-6);
        assert!((y - 960.0).abs() < 1e-6);
        let (x, y) = map_position(0.25, 0.5, rect, Turn::R180);
        assert!((x - (1280.0 + 540.0)).abs() < 1e-6);
        assert!((y - 640.0).abs() < 1e-6);
        let (x, y) = clamp_inside(map_position(1.0, 1.0, rect, Turn::Normal), rect);
        assert!(x < 2000.0 && y < 1280.0);
    }

    #[test]
    fn edge_swipe_triggers_and_edge_tap_replays() {
        let mut r = TouchRouter::default();
        let c = ctx();
        // Right edge swipe -> Quick settings.
        assert!(r.down(0, 1275.0, 400.0, ms(0), 10, c).is_empty());
        assert!(r.motion(0, 1265.0, 400.0, 20, c).is_empty());
        assert_eq!(
            r.motion(0, 1255.0, 400.0, 30, c),
            vec![TouchAction::EdgeSwipe {
                edge: Edge::Right,
                screen_at: (1275.0, 400.0),
            }]
        );
        assert!(r.up(0, 40).is_empty());

        // Left edge swipe -> Overview; bottom edge -> Start.
        assert!(r.down(0, 5.0, 400.0, ms(100), 100, c).is_empty());
        assert_eq!(
            r.motion(0, 25.0, 400.0, 110, c),
            vec![TouchAction::EdgeSwipe {
                edge: Edge::Left,
                screen_at: (5.0, 400.0),
            }]
        );
        assert!(r.up(0, 120).is_empty());
        assert!(r.down(0, 600.0, 795.0, ms(200), 200, c).is_empty());
        assert_eq!(
            r.motion(0, 600.0, 775.0, 210, c),
            vec![TouchAction::EdgeSwipe {
                edge: Edge::Bottom,
                screen_at: (600.0, 795.0),
            }]
        );
        assert!(r.up(0, 220).is_empty());

        // Tap at the edge reaches the program once lifted.
        assert!(r.down(0, 1276.0, 400.0, ms(300), 300, c).is_empty());
        assert_eq!(
            r.up(0, 350),
            vec![
                TouchAction::Down { slot: 0, x: 1276.0, y: 400.0, time: 300 },
                TouchAction::Frame,
                TouchAction::Up { slot: 0, time: 350 },
            ]
        );

        // Moving parallel along the edge gives the touch back to the program.
        assert!(r.down(0, 1276.0, 400.0, ms(400), 400, c).is_empty());
        assert_eq!(
            r.motion(0, 1276.0, 420.0, 420, c),
            vec![
                TouchAction::Down { slot: 0, x: 1276.0, y: 400.0, time: 400 },
                TouchAction::Frame,
                TouchAction::Motion { slot: 0, x: 1276.0, y: 420.0, time: 420 },
            ]
        );
        assert_eq!(r.up(0, 440), vec![TouchAction::Up { slot: 0, time: 440 }]);
    }

    #[test]
    fn edge_swipes_respect_osk_fullscreen_guarded_and_setting() {
        let mut r = TouchRouter::default();
        let mut c = ctx();
        c.osk_open = true;
        assert_eq!(
            r.down(0, 600.0, 795.0, ms(0), 1, c),
            vec![TouchAction::Down { slot: 0, x: 600.0, y: 795.0, time: 1 }]
        );
        r.up(0, 2);

        let mut disabled = ctx();
        disabled.fullscreen = true;
        assert_eq!(r.down(0, 1276.0, 400.0, ms(10), 10, disabled).len(), 1);
        r.up(0, 11);
        c = ctx();
        c.guarded = true;
        assert_eq!(r.down(0, 1276.0, 400.0, ms(20), 20, c).len(), 1);
        r.up(0, 21);
        c = ctx();
        c.edge_swipes = false;
        assert_eq!(r.down(0, 1276.0, 400.0, ms(30), 30, c).len(), 1);
        r.up(0, 31);
    }

    #[test]
    fn three_and_four_finger_swipes_cancel_client_and_stay_ignored_until_all_up() {
        let mut r = TouchRouter::default();
        let c = ctx();
        assert_eq!(r.down(0, 400.0, 400.0, ms(0), 1, c).len(), 1);
        assert_eq!(r.down(1, 450.0, 400.0, ms(40), 40, c).len(), 1);
        assert_eq!(
            r.down(2, 500.0, 400.0, ms(80), 80, c),
            vec![
                TouchAction::CancelClient,
                TouchAction::SwipeBegin { fingers: 3, screen_at: (450.0, 400.0), time: 80 },
            ]
        );
        // 4th finger adjusts centroid smoothly without jumping.
        assert!(r.down(3, 550.0, 400.0, ms(100), 100, c).is_empty());
        assert_eq!(
            r.motion(0, 360.0, 400.0, 120, c),
            vec![TouchAction::SwipeUpdate { dx: -10.0, dy: 0.0, time: 120 }]
        );
        // Lifting from 4 -> 3 keeps swipe alive; 3 -> 2 ends it; remaining up stays ignored.
        assert!(r.up(3, 140).is_empty());
        assert_eq!(
            r.up(2, 160),
            vec![TouchAction::SwipeEnd { cancelled: false, time: 160 }]
        );
        assert!(r.motion(0, 200.0, 400.0, 170, c).is_empty());
        assert!(r.up(1, 180).is_empty());
        assert!(r.up(0, 190).is_empty());
        // Next touch works normally again.
        assert_eq!(r.down(0, 400.0, 400.0, ms(300), 300, c).len(), 1);
        r.up(0, 310);

        // Late 3rd finger stays with the program.
        assert_eq!(r.down(0, 400.0, 400.0, ms(400), 400, c).len(), 1);
        assert_eq!(r.down(1, 450.0, 400.0, ms(420), 420, c).len(), 1);
        assert_eq!(
            r.down(2, 500.0, 400.0, ms(900), 900, c),
            vec![TouchAction::Down { slot: 2, x: 500.0, y: 400.0, time: 900 }]
        );
    }
}
