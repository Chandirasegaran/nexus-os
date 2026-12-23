use super::*;
use std::time::Duration;

fn ms(v: u64) -> Duration {
    Duration::from_millis(v)
}

#[test]
fn retarget_keeps_position_and_velocity() {
    for zeta in [1.0, 0.6] {
        let mut s = Spring::with_damping(0.0, 100.0, ms(0), ms(300), zeta);
        let (p, v) = (s.value(ms(40)), s.velocity(ms(40)));
        assert!(v > 0.0);
        s.retarget(0.0, ms(40));
        assert!((s.value(ms(40)) - p).abs() < 1e-9);
        assert!((s.velocity(ms(40)) - v).abs() < 1e-9);
        // Still moving forwards just after the reversal.
        assert!(s.value(ms(41)) > p);
        assert!(s.is_done(ms(2000)));
        assert_eq!(s.value(ms(2000)), 0.0);
    }
}

/// Step through frames at `hz`, retargeting at 100 ms, and read at 250 ms.
fn run(hz: u64) -> f64 {
    let mut s = Spring::new(0.0, 1.0, ms(0), ms(240));
    let mut turned = false;
    for i in 0.. {
        let t = Duration::from_nanos(i * 1_000_000_000 / hz);
        if !turned && t >= ms(100) {
            s.retarget(0.25, ms(100));
            turned = true;
        }
        let _ = s.value(t);
        if t >= ms(250) {
            break;
        }
    }
    s.value(ms(250))
}

#[test]
fn same_result_at_any_frame_rate() {
    let a = run(30);
    assert_eq!(a, run(60));
    assert_eq!(a, run(144));
}

#[test]
fn springs_and_tweens_settle_exactly() {
    let s = Spring::new(5.0, -3.0, ms(1000), ms(200));
    assert!(!s.is_done(ms(1100)));
    assert!(s.is_done(ms(1250)));
    assert_eq!(s.value(ms(1250)), -3.0);
    assert_eq!(s.velocity(ms(1250)), 0.0);
    // Close to the target just before settling, so the snap is invisible.
    assert!((s.value(ms(1195)) + 3.0).abs() < 0.02);

    let t = Tween::new(0.96, 1.0, ms(10), ms(200));
    assert_eq!(t.value(ms(0)), 0.96);
    assert!(!t.is_done(ms(209)));
    assert!(t.is_done(ms(210)));
    assert_eq!(t.value(ms(210)), 1.0);
}

#[test]
fn ease_curve_is_monotonic_and_fast_off_the_mark() {
    let mut last = 0.0;
    for i in 0..=100 {
        let y = EASE.solve(f64::from(i) / 100.0);
        assert!(y >= last - 1e-9);
        last = y;
    }
    assert_eq!(last, 1.0);
    assert!(EASE.solve(0.25) > 0.6);
}

#[test]
fn reduced_motion_ends_at_once() {
    let off = Policy::Off.apply(motion::WINDOW_OPEN);
    assert_eq!(off.duration, Duration::ZERO);
    assert_eq!(off.scale, 1.0);
    let t = Tween::new(0.0, 1.0, ms(5), off.duration);
    assert!(t.is_done(ms(5)));
    assert_eq!(t.value(ms(5)), 1.0);
    let s = Spring::new(0.0, 1.0, ms(5), off.duration);
    assert!(s.is_done(ms(5)));
    assert_eq!(s.value(ms(5)), 1.0);

    let fades = Policy::FadesOnly.apply(motion::WINDOW_OPEN);
    assert_eq!(fades.scale, 1.0);
    assert_eq!(fades.duration, motion::WINDOW_OPEN.duration);
    assert_eq!(
        Policy::FadesOnly.apply(motion::MAXIMIZE).duration,
        Duration::ZERO
    );
}

#[test]
fn table_matches_plan() {
    let lengths = [
        motion::HOVER,
        motion::MENU,
        motion::SEARCH,
        motion::WINDOW_OPEN,
        motion::WINDOW_CLOSE,
        motion::MINIMIZE,
        motion::MAXIMIZE,
        motion::WORKSPACE,
        motion::LOCK,
    ]
    .map(|s| s.duration.as_millis());
    assert_eq!(lengths, [120, 160, 160, 200, 140, 240, 240, 300, 300]);
}
