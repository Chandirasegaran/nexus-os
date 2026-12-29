//! What Network boost learns about the lines while it is on: how fast each one
//! is, what share of the new connections it should get, and whether it has
//! stopped answering. Only sums on numbers the root helper reads from the
//! kernel (docs/network-boost.md); nothing here opens a socket or reads a file.

use std::{
    collections::{HashMap, HashSet},
    net::Ipv4Addr,
    time::{Duration, Instant},
};

use crate::boost::{LOCAL, Line};

/// The shortest time between two looks at the counters. The helper also looks
/// right after a new choice, which says nothing about speed or silence.
const SPACING: Duration = Duration::from_millis(2500);
/// Time constants of the speed estimate: up fast, down slowly.
const RISE: f64 = 3.0;
const FALL: f64 = 60.0;
/// In bytes a second. Below this a line carries nothing that says how fast it
/// is: its estimate stays.
const CARRIES: f64 = 32_000.0;
/// A line counts as measured once it has done this (1 Mbit/s).
const MEASURED: f64 = 125_000.0;
/// Under this, with connections stuck, a line has received almost nothing:
/// ARP and other broadcasts stay below it.
const QUIET: f64 = 5_000.0;
/// What a line has to receive between two connectivity checks to show by
/// itself that it works.
const REAL: u64 = 100_000;
/// The weight of the best line, and the least any line gets, so that a wrong
/// estimate is put right by what the line then carries.
const BEST: u32 = 16;
const LEAST: u32 = 4;
/// Weights are written again only when one differs by this much.
const STEP: u32 = 3;
/// How long a line that stopped answering is left out.
pub const SILENCE: Duration = Duration::from_secs(60);
/// NetworkManager looks for the internet every five minutes by itself: too
/// slow for a line that new connections are sent to.
pub const CHECK: Duration = Duration::from_secs(15);
/// The same while a phone is shared: each look costs it data and battery.
pub const CHECK_PHONE: Duration = Duration::from_secs(120);

/// How often NetworkManager is asked while `spread` take new connections.
pub fn check_interval(spread: &[&Line]) -> Duration {
    if spread.iter().any(|l| l.phone) {
        CHECK_PHONE
    } else {
        CHECK
    }
}

/// What the kernel says of one line now.
#[derive(Debug, Clone, Copy)]
pub struct Sample<'a> {
    pub uuid: &'a str,
    /// Of the interface.
    pub index: u32,
    pub address: Ipv4Addr,
    /// Bytes the interface has received so far.
    pub received: u64,
}

#[derive(Debug, Default)]
struct State {
    index: u32,
    counter: u64,
    /// Bytes a second since the look before.
    rate: f64,
    estimate: f64,
    measured: bool,
    /// Looks in a row with connections stuck and nothing coming in.
    suspicious: u32,
    silent_until: Option<Instant>,
    /// Bytes since the last connectivity check was due.
    since_check: u64,
}

#[derive(Debug, Default)]
pub struct Meter {
    lines: HashMap<String, State>,
    looked: Option<Instant>,
    /// The weights in use, by UUID.
    applied: HashMap<String, u32>,
}

impl Meter {
    /// Take in the counters and, for each line's address, how many different
    /// servers leave it waiting (see [`stuck`]). `true` when NetworkManager
    /// should be asked at once. Does nothing when called again too soon.
    pub fn sample(
        &mut self,
        samples: &[Sample],
        stuck: &HashMap<Ipv4Addr, usize>,
        now: Instant,
    ) -> bool {
        let seconds = match self.looked {
            Some(then) if now.saturating_duration_since(then) < SPACING => return false,
            Some(then) => now.saturating_duration_since(then).as_secs_f64(),
            None => 0.0,
        };
        self.looked = Some(now);
        self.lines
            .retain(|uuid, _| samples.iter().any(|s| s.uuid == uuid));
        let mut ask = false;
        for sample in samples {
            let line = self.lines.entry(sample.uuid.to_owned()).or_default();
            // New here, another interface, or a counter that started again.
            if line.index != sample.index || sample.received < line.counter {
                *line = State {
                    index: sample.index,
                    counter: sample.received,
                    ..State::default()
                };
                continue;
            }
            if seconds == 0.0 {
                continue;
            }
            let received = sample.received - line.counter;
            line.counter = sample.received;
            line.since_check = line.since_check.saturating_add(received);
            line.rate = received as f64 / seconds;
            if line.rate > line.estimate {
                line.estimate += (line.rate - line.estimate) * step(seconds, RISE);
            } else if line.rate >= CARRIES {
                line.estimate += (line.rate - line.estimate) * step(seconds, FALL);
            }
            line.measured |= line.estimate >= MEASURED;

            if let Some(until) = line.silent_until {
                if now >= until {
                    line.silent_until = None;
                    line.suspicious = 0;
                    // It comes back only if it still has the internet.
                    ask = true;
                }
                continue;
            }
            let waiting = stuck.get(&sample.address).copied().unwrap_or(0);
            if waiting >= 2 && line.rate < QUIET {
                line.suspicious += 1;
                ask |= line.suspicious == 1;
                if line.suspicious >= 2 {
                    line.silent_until = Some(now + SILENCE);
                }
            } else {
                line.suspicious = 0;
            }
        }
        // An idle line with a low estimate gets another chance, slowly.
        let half = self
            .lines
            .values()
            .filter(|l| l.measured)
            .fold(0.0, |best: f64, l| best.max(l.estimate))
            / 2.0;
        for line in self.lines.values_mut() {
            if line.measured && line.rate < CARRIES && line.estimate < half {
                line.estimate += (half - line.estimate) * step(seconds, FALL);
            }
        }
        ask
    }

    /// Whether this line stopped answering and is left out for now.
    pub fn silent(&self, uuid: &str) -> bool {
        self.lines
            .get(uuid)
            .is_some_and(|l| l.silent_until.is_some())
    }

    /// Whether each of these has received real data since the last check was
    /// due, and starts counting anew.
    pub fn all_received(&mut self, spread: &[&Line]) -> bool {
        let all = !spread.is_empty()
            && spread.iter().all(|line| {
                self.lines
                    .get(&line.uuid)
                    .is_some_and(|l| l.since_check >= REAL)
            });
        for line in self.lines.values_mut() {
            line.since_check = 0;
        }
        all
    }

    /// The share of new connections for each of `spread`, in its order. All
    /// the same until every one of them has been measured.
    pub fn weights(&mut self, spread: &[&Line]) -> Vec<u32> {
        let scores: Option<Vec<f64>> = spread
            .iter()
            .map(|line| {
                let l = self.lines.get(&line.uuid).filter(|l| l.measured)?;
                // Half as much for a line that is full right now.
                let used = (l.rate / l.estimate).clamp(0.0, 1.0);
                Some(l.estimate * (1.0 - 0.5 * used))
            })
            .collect();
        let new: Vec<u32> = match scores {
            Some(scores) => {
                let best = scores.iter().fold(0.0, |a: f64, b| a.max(*b));
                scores
                    .iter()
                    .map(|s| ((f64::from(BEST) * s / best).round() as u32).max(LEAST))
                    .collect()
            }
            None => vec![BEST; spread.len()],
        };
        let keep = self.applied.len() == spread.len()
            && spread.iter().zip(&new).all(|(line, new)| {
                self.applied
                    .get(&line.uuid)
                    .is_some_and(|old| old.abs_diff(*new) < STEP)
            });
        if !keep {
            self.applied = spread
                .iter()
                .zip(&new)
                .map(|(l, w)| (l.uuid.clone(), *w))
                .collect();
        }
        spread.iter().map(|l| self.applied[&l.uuid]).collect()
    }
}

/// How far towards a new value after `seconds`, with time constant `tau`.
fn step(seconds: f64, tau: f64) -> f64 {
    1.0 - (-seconds / tau).exp()
}

/// From the text of `/proc/net/tcp`: for each local address, the number of
/// different servers on the internet that do not answer it: a connection being
/// made that was already asked again, or one with data sent twice more. A line
/// that cannot be read is left out.
pub fn stuck(table: &str) -> HashMap<Ipv4Addr, usize> {
    let mut seen: HashSet<(Ipv4Addr, Ipv4Addr)> = HashSet::new();
    for line in table.lines() {
        let fields: Vec<&str> = line.split_ascii_whitespace().collect();
        let [_, local, remote, state, _, _, retransmits, ..] = fields[..] else {
            continue;
        };
        let (Some(local), Some(remote), Ok(state), Ok(retransmits)) = (
            address(local),
            address(remote),
            u8::from_str_radix(state, 16),
            u32::from_str_radix(retransmits, 16),
        ) else {
            continue;
        };
        // 2 SYN_SENT, 1 ESTABLISHED. A printer or a disk at home that is
        // switched off says nothing about the line.
        let waits = (state == 2 && retransmits >= 1) || (state == 1 && retransmits >= 2);
        if waits && internet(remote) {
            seen.insert((local, remote));
        }
    }
    let mut count = HashMap::new();
    for (local, _) in seen {
        *count.entry(local).or_insert(0) += 1;
    }
    count
}

/// The address of `AABBCCDD:PORT`, which the kernel prints as the number the
/// four bytes are on this machine.
fn address(field: &str) -> Option<Ipv4Addr> {
    let (hex, port) = field.split_once(':')?;
    if hex.len() != 8 || port.len() != 4 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let number = u32::from_str_radix(hex, 16).ok()?;
    Some(Ipv4Addr::from(number.to_ne_bytes()))
}

/// Not this computer, a private network or a group of computers.
fn internet(address: Ipv4Addr) -> bool {
    !address.is_loopback()
        && !address.is_unspecified()
        && !LOCAL.iter().any(|net| {
            net.split_once('/').is_some_and(|(base, bits)| {
                let (Ok(base), Ok(bits)) = (base.parse::<Ipv4Addr>(), bits.parse::<u32>()) else {
                    return false;
                };
                let mask = u32::MAX << (32 - bits);
                u32::from(address) & mask == u32::from(base)
            })
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    const MB: u64 = 1_000_000;

    fn line(uuid: &str, third: u8) -> Line {
        Line {
            uuid: uuid.into(),
            interface: uuid.into(),
            connectivity: 4,
            route: Some(crate::boost::Route {
                address: Ipv4Addr::new(192, 168, third, 50),
                prefix: 24,
                gateway: Ipv4Addr::new(192, 168, third, 1),
            }),
            ..Line::default()
        }
    }

    /// Two lines looked at every three seconds.
    struct Two {
        meter: Meter,
        a: Line,
        b: Line,
        now: Instant,
        counters: [u64; 2],
    }

    impl Two {
        fn new() -> Self {
            let mut two = Self {
                meter: Meter::default(),
                a: line("a", 1),
                b: line("b", 2),
                now: Instant::now(),
                counters: [0; 2],
            };
            two.tick([0, 0], &[0, 0]);
            two
        }

        /// Three seconds pass with these Mbit/s coming in and this many
        /// servers stuck.
        fn tick(&mut self, mbit: [u64; 2], stuck: &[usize; 2]) -> bool {
            self.now += Duration::from_secs(3);
            for (counter, mbit) in self.counters.iter_mut().zip(mbit) {
                *counter += mbit * MB / 8 * 3;
            }
            let waiting = [&self.a, &self.b]
                .iter()
                .zip(stuck)
                .map(|(l, n)| (l.route.unwrap().address, *n))
                .collect();
            let samples = [&self.a, &self.b].map(|l| Sample {
                uuid: &l.uuid,
                index: if l.uuid == "a" { 2 } else { 3 },
                address: l.route.unwrap().address,
                received: self.counters[usize::from(l.uuid == "b")],
            });
            self.meter.sample(&samples, &waiting, self.now)
        }

        fn weights(&mut self) -> Vec<u32> {
            self.meter.weights(&[&self.a, &self.b])
        }

        fn estimate(&self, uuid: &str) -> f64 {
            self.meter.lines[uuid].estimate * 8.0 / MB as f64
        }
    }

    #[test]
    fn lines_of_50_and_30_get_16_and_10() {
        let mut two = Two::new();
        assert_eq!(two.weights(), [16, 16], "nothing known yet");
        for _ in 0..10 {
            two.tick([50, 30], &[0, 0]);
        }
        assert_eq!(two.weights(), [16, 10], "both full");
        for _ in 0..10 {
            two.tick([0, 0], &[0, 0]);
        }
        assert_eq!(two.weights(), [16, 10], "quiet keeps what was learned");
    }

    #[test]
    fn all_weigh_the_same_until_each_is_measured() {
        let mut two = Two::new();
        for _ in 0..10 {
            two.tick([50, 0], &[0, 0]);
        }
        assert_eq!(two.weights(), [16, 16]);
    }

    #[test]
    fn a_line_with_room_gets_more_than_a_full_one_of_the_same_speed() {
        let mut two = Two::new();
        for _ in 0..10 {
            two.tick([40, 40], &[0, 0]);
        }
        assert_eq!(two.weights(), [16, 16]);
        two.tick([40, 0], &[0, 0]);
        assert_eq!(two.weights(), [8, 16]);
    }

    #[test]
    fn the_estimate_rises_fast_and_falls_slowly() {
        let mut two = Two::new();
        two.tick([50, 30], &[0, 0]);
        assert!(
            (two.estimate("a") - 31.6).abs() < 0.5,
            "{}",
            two.estimate("a")
        );
        for _ in 0..5 {
            two.tick([50, 30], &[0, 0]);
        }
        two.tick([10, 30], &[0, 0]);
        assert!(two.estimate("a") > 46.0, "one slower look hardly counts");
        for _ in 0..19 {
            two.tick([10, 30], &[0, 0]);
        }
        let after_a_minute = two.estimate("a");
        assert!((20.0..30.0).contains(&after_a_minute), "{after_a_minute}");
    }

    #[test]
    fn a_wrong_low_estimate_recovers() {
        let mut two = Two::new();
        // A slow server made line b look slow.
        for _ in 0..10 {
            two.tick([50, 2], &[0, 0]);
        }
        assert_eq!(two.weights(), [16, LEAST], "little, but never starved");
        // Idle: up to half of the best, and no further.
        for _ in 0..100 {
            two.tick([0, 0], &[0, 0]);
        }
        let idle = two.estimate("b");
        assert!((24.0..=25.1).contains(&idle), "{idle}");
        assert_eq!(two.weights(), [16, 8]);
        // And what it then carries puts the rest right.
        for _ in 0..10 {
            two.tick([50, 30], &[0, 0]);
        }
        assert!((29.0..31.0).contains(&two.estimate("b")));
        two.meter.weights(&[&two.a]);
        assert_eq!(two.weights(), [16, 10], "worked out again");
    }

    #[test]
    fn weights_stay_until_one_differs_by_three() {
        let mut two = Two::new();
        for _ in 0..40 {
            two.tick([40, 40], &[0, 0]);
        }
        assert_eq!(two.weights(), [16, 16]);
        for _ in 0..3 {
            two.tick([40, 36], &[0, 0]);
        }
        assert_eq!(two.weights(), [16, 16], "a small change is not written");
        // Another set of lines is.
        let alone = two.meter.weights(&[&two.b]);
        assert_eq!(alone, [16]);
    }

    #[test]
    fn a_counter_that_goes_back_or_a_new_interface_starts_over() {
        let mut two = Two::new();
        for _ in 0..5 {
            two.tick([50, 30], &[0, 0]);
        }
        two.counters[0] = 0;
        two.tick([0, 30], &[0, 0]);
        assert_eq!(two.estimate("a"), 0.0);
        assert!(two.estimate("b") > 0.0);

        let sample = Sample {
            uuid: "b",
            index: 9,
            address: Ipv4Addr::new(192, 168, 2, 50),
            received: u64::MAX,
        };
        two.now += Duration::from_secs(3);
        two.meter.sample(&[sample], &HashMap::new(), two.now);
        assert_eq!(two.estimate("b"), 0.0);
        assert!(
            !two.meter.lines.contains_key("a"),
            "gone lines are forgotten"
        );
    }

    #[test]
    fn looking_again_too_soon_does_nothing() {
        let mut two = Two::new();
        two.tick([0, 0], &[0, 3]);
        let now = two.now + Duration::from_millis(10);
        let sample = Sample {
            uuid: "b",
            index: 3,
            address: Ipv4Addr::new(192, 168, 2, 50),
            received: 0,
        };
        let waiting = HashMap::from([(sample.address, 3)]);
        assert!(!two.meter.sample(&[sample], &waiting, now));
        assert!(!two.meter.silent("b"), "one look, however often asked");
    }

    #[test]
    fn one_dead_server_never_takes_a_line_out() {
        let mut two = Two::new();
        for _ in 0..20 {
            assert!(!two.tick([0, 0], &[0, 1]));
        }
        assert!(!two.meter.silent("b"));
    }

    #[test]
    fn two_stuck_servers_take_a_quiet_line_out_at_the_second_look() {
        let mut two = Two::new();
        assert!(two.tick([0, 0], &[0, 2]), "NetworkManager is asked at once");
        assert!(!two.meter.silent("b"));
        assert!(!two.tick([0, 0], &[0, 2]), "asked once");
        assert!(two.meter.silent("b"));
        assert!(!two.meter.silent("a"));
        // For a minute; then NetworkManager is asked before it takes part.
        for _ in 0..19 {
            assert!(!two.tick([0, 0], &[0, 0]));
            assert!(two.meter.silent("b"));
        }
        assert!(two.tick([0, 0], &[0, 0]));
        assert!(!two.meter.silent("b"));
    }

    #[test]
    fn not_while_data_arrives() {
        let mut two = Two::new();
        for _ in 0..5 {
            assert!(!two.tick([5, 5], &[0, 4]));
        }
        assert!(!two.meter.silent("b"));
        // One quiet look between two with data is not enough either.
        two.tick([0, 0], &[0, 4]);
        two.tick([5, 5], &[0, 4]);
        two.tick([0, 0], &[0, 4]);
        assert!(!two.meter.silent("b"));
    }

    #[test]
    fn a_check_is_left_out_only_when_every_line_brought_data() {
        let mut two = Two::new();
        two.tick([8, 8], &[0, 0]);
        assert!(two.meter.all_received(&[&two.a, &two.b]));
        assert!(!two.meter.all_received(&[&two.a, &two.b]), "counts anew");
        two.tick([8, 0], &[0, 0]);
        assert!(!two.meter.all_received(&[&two.a, &two.b]));
        assert!(!two.meter.all_received(&[]), "nothing shared, look");
    }

    #[test]
    fn a_phone_is_looked_at_less_often() {
        let (a, mut b) = (line("a", 1), line("b", 2));
        assert_eq!(check_interval(&[&a, &b]), CHECK);
        b.phone = true;
        assert_eq!(check_interval(&[&a, &b]), CHECK_PHONE);
    }

    /// One row as the kernel writes it.
    fn row(local: [u8; 4], remote: [u8; 4], state: u8, retransmits: u32) -> String {
        let hex = |a: [u8; 4]| format!("{:08X}", u32::from_ne_bytes(a));
        format!(
            "   0: {}:C350 {}:0050 {state:02X} 00000001:00000000 01:00000064 {retransmits:08X}     0        0 1 2\n",
            hex(local),
            hex(remote)
        )
    }

    #[test]
    fn stuck_servers_are_counted_once_each() {
        let us = [192, 168, 2, 50];
        let head = "  sl  local_address rem_address   st tx_queue rx_queue tr tm->when retrnsmt   uid  timeout inode\n";
        let text = [
            head.to_owned(),
            row(us, [203, 0, 113, 1], 2, 1),
            row(us, [203, 0, 113, 1], 2, 3),
            row(us, [203, 0, 113, 2], 1, 2),
            row(us, [203, 0, 113, 3], 2, 0), // just asked
            row(us, [203, 0, 113, 4], 1, 1), // sent again once
            row(us, [203, 0, 113, 5], 8, 5), // closing
            row(us, [192, 168, 2, 9], 2, 4), // a printer that is off
            row(us, [10, 0, 0, 9], 2, 4),
            row(us, [100, 100, 0, 9], 2, 4),
            row([192, 168, 1, 50], [203, 0, 113, 1], 2, 1),
        ]
        .concat();
        let found = stuck(&text);
        assert_eq!(found[&Ipv4Addr::from(us)], 2);
        assert_eq!(found[&Ipv4Addr::new(192, 168, 1, 50)], 1);
    }

    #[test]
    fn text_that_cannot_be_read_is_left_out() {
        let good = row([192, 168, 2, 50], [203, 0, 113, 1], 2, 1);
        for bad in [
            "",
            "\n\n",
            "0:",
            "0: zz:0050 yy:0050 02 a b 00000001",
            "0: 3202A8C0 017100CB:0050 02 a b 00000001",
            "0: 3202A8C:00500 017100CB:0050 02 a b 00000001",
            "0: +202A8C0:0050 017100CB:0050 02 a b 00000001",
            "0: 3202A8C0:0050 017100CB:0050 GG a b 00000001",
            "0: 3202A8C0:0050 017100CB:0050 02 a b FFFFFFFFFF",
            "0: 3202A8C0:0050 017100CB:0050 02 a b -1",
            "é: é:é é:é é é é é",
        ] {
            assert!(stuck(bad).is_empty(), "{bad:?}");
            assert_eq!(stuck(&format!("{bad}\n{good}")).len(), 1, "{bad:?}");
        }
    }
}
