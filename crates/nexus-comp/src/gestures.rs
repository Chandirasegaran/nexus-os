//! Three- and four-finger swipes, independent of where they come from.

use std::time::Duration;

/// Finger travel that equals one workspace.
const WORKSPACE_TRAVEL: f64 = 300.0;
/// Finger travel that fully opens the overview.
const OVERVIEW_TRAVEL: f64 = 200.0;
/// Travel before we decide which way the swipe goes.
const SLOP: f64 = 16.0;
const DESKTOP_TRAVEL: f64 = 80.0;
/// Speed (px/s) that counts as a flick.
const FLICK: f64 = 500.0;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Step {
    None,
    /// Offset in workspaces from the active one; positive is towards the next.
    WorkspaceDrag(f64),
    /// -1, 0 or 1.
    WorkspaceEnd(i32),
    /// 0 closed, 1 open.
    OverviewDrag(f64),
    OverviewEnd(bool),
    ShowDesktop,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Axis {
    Undecided,
    Horizontal,
    Overview,
    Down,
}

#[derive(Debug, Clone, Copy)]
struct Swipe {
    axis: Axis,
    x: f64,
    y: f64,
    vx: f64,
    vy: f64,
    last: Duration,
    overview_at_start: bool,
}

#[derive(Debug, Default)]
pub struct Recognizer {
    swipe: Option<Swipe>,
}

impl Recognizer {
    /// Returns whether the swipe is ours. Others go to the application.
    pub fn begin(&mut self, fingers: u32, overview_open: bool, now: Duration) -> bool {
        self.swipe = (3..=4).contains(&fingers).then_some(Swipe {
            axis: Axis::Undecided,
            x: 0.0,
            y: 0.0,
            vx: 0.0,
            vy: 0.0,
            last: now,
            overview_at_start: overview_open,
        });
        self.swipe.is_some()
    }

    pub fn active(&self) -> bool {
        self.swipe.is_some()
    }

    pub fn update(&mut self, dx: f64, dy: f64, now: Duration) -> Step {
        let Some(s) = &mut self.swipe else {
            return Step::None;
        };
        if !dx.is_finite() || !dy.is_finite() {
            return Step::None;
        }
        s.x += dx;
        s.y += dy;
        let dt = now.saturating_sub(s.last).as_secs_f64().max(0.004);
        s.last = now;
        s.vx = 0.5 * s.vx + 0.5 * dx / dt;
        s.vy = 0.5 * s.vy + 0.5 * dy / dt;
        if s.axis == Axis::Undecided && s.x.hypot(s.y) >= SLOP {
            s.axis = if s.x.abs() > s.y.abs() {
                Axis::Horizontal
            } else if s.y < 0.0 || s.overview_at_start {
                Axis::Overview
            } else {
                Axis::Down
            };
        }
        match s.axis {
            Axis::Horizontal if !s.overview_at_start => {
                Step::WorkspaceDrag((-s.x / WORKSPACE_TRAVEL).clamp(-1.0, 1.0))
            }
            Axis::Overview => Step::OverviewDrag(overview_value(s)),
            _ => Step::None,
        }
    }

    pub fn end(&mut self, cancelled: bool) -> Step {
        let Some(s) = self.swipe.take() else {
            return Step::None;
        };
        match s.axis {
            Axis::Horizontal if !s.overview_at_start => {
                let offset = -s.x / WORKSPACE_TRAVEL;
                let flick = -s.vx;
                let step = if cancelled {
                    0
                } else if flick.abs() > FLICK && flick.signum() == offset.signum() {
                    flick.signum() as i32
                } else if offset.abs() > 0.5 {
                    offset.signum() as i32
                } else {
                    0
                };
                Step::WorkspaceEnd(step)
            }
            Axis::Overview => {
                let value = overview_value(&s);
                let open = if cancelled {
                    s.overview_at_start
                } else if s.vy.abs() > FLICK {
                    s.vy < 0.0
                } else {
                    value > 0.5
                };
                Step::OverviewEnd(open)
            }
            Axis::Down if !cancelled && s.y > DESKTOP_TRAVEL => Step::ShowDesktop,
            _ => Step::None,
        }
    }
}

fn overview_value(s: &Swipe) -> f64 {
    let base = if s.overview_at_start { 1.0 } else { 0.0 };
    (base - s.y / OVERVIEW_TRAVEL).clamp(0.0, 1.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(fingers: u32, open: bool, moves: &[(f64, f64)], step_ms: u64) -> (Vec<Step>, Step) {
        let mut r = Recognizer::default();
        assert!(r.begin(fingers, open, Duration::ZERO));
        let mut t = 0;
        let during = moves
            .iter()
            .map(|(dx, dy)| {
                t += step_ms;
                r.update(*dx, *dy, Duration::from_millis(t))
            })
            .collect();
        (during, r.end(false))
    }

    #[test]
    fn horizontal_follows_fingers_and_commits_past_half() {
        let (during, end) = run(3, false, &[(-90.0, 2.0), (-90.0, 0.0)], 200);
        assert_eq!(during[0], Step::WorkspaceDrag(0.3));
        assert_eq!(during[1], Step::WorkspaceDrag(0.6));
        assert_eq!(end, Step::WorkspaceEnd(1));
        let (_, end) = run(4, false, &[(60.0, 0.0)], 200);
        assert_eq!(end, Step::WorkspaceEnd(0));
        // A quick flick commits even when short.
        let (_, end) = run(3, false, &[(40.0, 0.0), (40.0, 0.0)], 10);
        assert_eq!(end, Step::WorkspaceEnd(-1));
    }

    #[test]
    fn up_opens_overview_down_closes_it_or_shows_desktop() {
        let (during, end) = run(3, false, &[(0.0, -100.0), (0.0, -40.0)], 200);
        assert_eq!(during[0], Step::OverviewDrag(0.5));
        assert_eq!(end, Step::OverviewEnd(true));
        let (_, end) = run(3, true, &[(0.0, 150.0)], 200);
        assert_eq!(end, Step::OverviewEnd(false));
        let (_, end) = run(3, false, &[(0.0, 120.0)], 200);
        assert_eq!(end, Step::ShowDesktop);
    }

    #[test]
    fn two_fingers_are_not_ours_and_cancel_undoes() {
        let mut r = Recognizer::default();
        assert!(!r.begin(2, false, Duration::ZERO));
        assert_eq!(r.update(100.0, 0.0, Duration::ZERO), Step::None);
        assert!(r.begin(3, false, Duration::ZERO));
        r.update(-290.0, 0.0, Duration::from_millis(100));
        assert_eq!(r.end(true), Step::WorkspaceEnd(0));
        assert!(r.begin(3, false, Duration::ZERO));
        assert_eq!(r.update(f64::NAN, 0.0, Duration::ZERO), Step::None);
        assert_eq!(r.end(false), Step::None);
    }
}
