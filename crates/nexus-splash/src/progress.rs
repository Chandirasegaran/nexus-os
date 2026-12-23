//! How the ring moves. A goal is predicted from the real steps and the times of
//! the last start; a critically damped spring follows it, so speed never jumps
//! and the ring never goes back. The goal only ever grows and stays short of
//! the next step, and so does the ring.

/// The boot steps, in the order they happen, with the time each took on a
/// first start (milliseconds after the screen program started).
pub const STEPS: [(&str, u32); 5] = [
    ("root", 1500),
    ("local-fs", 2500),
    ("sysinit", 3200),
    ("basic", 4000),
    ("user-sessions", 5500),
];

#[derive(Debug, Clone, Copy)]
pub struct Spring {
    pub x: f64,
    pub v: f64,
    pub omega: f64,
}

impl Default for Spring {
    fn default() -> Self {
        Self {
            x: 0.0,
            v: 0.0,
            omega: 7.0,
        }
    }
}

impl Spring {
    pub fn advance(&mut self, goal: f64, dt: f64) {
        let mut left = dt.clamp(0.0, 0.25);
        while left > 0.0 {
            let h = left.min(0.001);
            let w = self.omega;
            self.v += (w * w * (goal - self.x) - 2.0 * w * self.v) * h;
            self.x = (self.x + self.v.max(0.0) * h).min(1.0);
            left -= h;
        }
        if goal >= 1.0 && self.x > 0.999 {
            self.x = 1.0;
            self.v = 0.0;
        }
    }

    pub fn settled(&self, goal: f64) -> bool {
        goal - self.x < 0.0005 && self.v.abs() < 0.002
    }
}

/// When each step is expected, in seconds. Read from the last start.
#[derive(Debug, Clone, PartialEq)]
pub struct Times(pub [f64; STEPS.len()]);

impl Default for Times {
    fn default() -> Self {
        Self(STEPS.map(|s| f64::from(s.1) / 1000.0))
    }
}

impl Times {
    /// `name milliseconds` lines, one for every step, never going back.
    pub fn parse(text: &str) -> Option<Self> {
        if text.len() > 512 {
            return None;
        }
        let mut lines = text.lines();
        let mut out = [0.0; STEPS.len()];
        let mut before = 0;
        for (i, (name, _)) in STEPS.iter().enumerate() {
            let (n, ms) = lines.next()?.split_once(' ')?;
            let ms: u32 = ms.parse().ok()?;
            if n != *name || ms < before || ms > 600_000 {
                return None;
            }
            before = ms;
            out[i] = f64::from(ms) / 1000.0;
        }
        (lines.next().is_none() && before > 0).then_some(Self(out))
    }

    pub fn to_text(&self) -> String {
        STEPS
            .iter()
            .zip(self.0)
            .map(|((n, _), t)| format!("{n} {}\n", (t * 1000.0).round() as u32))
            .collect()
    }
}

/// The boot's progress. Time is what has passed since the program started,
/// without the time spent waiting for a password.
#[derive(Debug, Clone)]
pub struct Boot {
    expected: Times,
    /// The time each step really arrived.
    pub arrived: [Option<f64>; STEPS.len()],
    reached: usize,
    since: f64,
    finished: bool,
}

impl Boot {
    pub fn new(expected: Times) -> Self {
        Self {
            expected,
            arrived: [None; STEPS.len()],
            reached: 0,
            since: 0.0,
            finished: false,
        }
    }

    pub fn step(&mut self, name: &str, at: f64) -> bool {
        let Some(i) = STEPS.iter().position(|s| s.0 == name) else {
            return false;
        };
        self.arrived[i].get_or_insert(at);
        if i + 1 > self.reached {
            self.reached = i + 1;
            self.since = at;
        }
        if self.reached == STEPS.len() {
            self.finished = true;
        }
        true
    }

    pub fn finish(&mut self) {
        self.finished = true;
    }

    pub fn finished(&self) -> bool {
        self.finished
    }

    fn place(&self, i: usize) -> f64 {
        let end = self.expected.0[STEPS.len() - 1];
        if i == 0 {
            0.0
        } else {
            self.expected.0[i - 1] / end
        }
    }

    pub fn goal(&self, t: f64) -> f64 {
        if self.finished {
            return 1.0;
        }
        let i = self.reached;
        let (from, to) = (self.place(i), self.place(i + 1));
        let before = if i == 0 { 0.0 } else { self.expected.0[i - 1] };
        let length = (self.expected.0[i] - before).max(0.1);
        from + (to - from) * 0.85 * (1.0 - (-1.8 * (t - self.since).max(0.0) / length).exp())
    }

    /// This start's times, for the next one; steps that never came keep the
    /// expected time.
    pub fn measured(&self) -> Times {
        let mut out = self.expected.0;
        let mut floor = 0.0;
        for (i, t) in out.iter_mut().enumerate() {
            *t = self.arrived[i].unwrap_or(*t).max(floor);
            floor = *t;
        }
        Times(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Runs a boot whose steps come at `steps`; returns (time, x, v) samples.
    fn run(steps: &[(&str, f64)], finish: f64) -> (Vec<(f64, f64, f64)>, Vec<f64>) {
        let mut boot = Boot::new(Times::default());
        let mut spring = Spring::default();
        let (mut out, mut caps) = (Vec::new(), Vec::new());
        let dt = 1.0 / 240.0;
        let mut t = 0.0;
        while t < 30.0 {
            for (name, at) in steps {
                if *at <= t {
                    boot.step(name, *at);
                }
            }
            if t >= finish {
                boot.finish();
                spring.omega = 14.0;
            }
            spring.advance(boot.goal(t), dt);
            out.push((t, spring.x, spring.v));
            caps.push(if boot.finished() {
                1.0
            } else {
                boot.place(boot.reached + 1)
            });
            t += dt;
        }
        (out, caps)
    }

    #[test]
    fn monotonic_smooth_and_never_past_the_next_step() {
        let cases: [&[(&str, f64)]; 3] = [
            // Early, late and all at once.
            &[
                ("root", 0.2),
                ("local-fs", 0.3),
                ("sysinit", 0.4),
                ("basic", 0.5),
            ],
            &[
                ("root", 4.0),
                ("local-fs", 9.0),
                ("sysinit", 9.1),
                ("basic", 14.0),
            ],
            &[("basic", 2.0)],
        ];
        for steps in cases {
            let (samples, caps) = run(steps, 20.0);
            for (i, pair) in samples.windows(2).enumerate() {
                let (a, b) = (pair[0], pair[1]);
                assert!(b.1 >= a.1, "went back at {}", b.0);
                // No jump of speed: acceleration stays bounded.
                assert!(
                    (b.2 - a.2).abs() < 200.0 / 240.0 || b.1 >= 1.0,
                    "speed jumped at {}: {} {}",
                    b.0,
                    a.2,
                    b.2
                );
                assert!(b.1 <= caps[i + 1] + 1e-9, "passed a step at {}", b.0);
            }
            assert_eq!(samples.last().unwrap().1, 1.0);
        }
    }

    #[test]
    fn closes_soon_after_the_end() {
        let (samples, _) = run(&[("root", 1.0)], 2.0);
        let done = samples.iter().find(|s| s.1 >= 1.0).unwrap().0;
        assert!(done < 2.8, "{done}");
    }

    #[test]
    fn times_round_trip_and_reject_nonsense() {
        let t = Times::default();
        assert_eq!(Times::parse(&t.to_text()), Some(t));
        for bad in [
            "",
            "root 1\n",
            "root 5\nlocal-fs 4\nsysinit 6\nbasic 7\nuser-sessions 8\n",
        ] {
            assert_eq!(Times::parse(bad), None, "{bad:?}");
        }
    }
}
