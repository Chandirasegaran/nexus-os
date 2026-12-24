//! One request with `curl`, cut at a size, and whether there is a way out.

use crate::Error;
use serde_json::Value;
use std::{
    io::Read,
    process::{Command, Stdio},
};

const ANSWER: u64 = 200_000;

/// Whether there is a way out: a default route in the kernel's tables.
fn route(v4: &str, v6: &str) -> bool {
    let four = v4.lines().skip(1).any(|l| {
        let mut f = l.split_whitespace();
        f.next().is_some_and(|i| i != "lo") && f.next() == Some("00000000")
    });
    let six = v6.lines().any(|l| {
        let f: Vec<&str> = l.split_whitespace().collect();
        f.len() == 10 && f[9] != "lo" && f[1] == "00" && f[0].bytes().all(|b| b == b'0')
    });
    four || six
}

pub(crate) fn online() -> bool {
    // A table that cannot be read has no route in it.
    let read = |p| std::fs::read_to_string(p).unwrap_or_default();
    route(&read("/proc/net/route"), &read("/proc/net/ipv6_route"))
}

/// A server on this computer that stands in for Open-Meteo in tests.
pub(crate) fn stand_in() -> Option<String> {
    std::env::var("NEXUS_WEATHER_URL")
        .ok()
        .filter(|u| u.starts_with("http://127.0.0.1:"))
}

pub(crate) fn get(url: &str, proto: &str) -> Result<Value, Error> {
    let mut child = Command::new("curl")
        .args([
            "-q",
            "--silent",
            "--fail",
            "--proto",
            proto,
            "--max-time",
            "10",
            "--max-filesize",
            "200000",
            url,
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .spawn()
        .map_err(|e| Error::Curl(e.to_string()))?;
    let mut body = Vec::new();
    if let Some(out) = child.stdout.take()
        && out.take(ANSWER + 1).read_to_end(&mut body).is_err()
    {
        body.clear();
    }
    if body.len() as u64 > ANSWER {
        // It has ended or is ending; either way it is not waited for twice.
        let _ = child.kill();
        let _ = child.wait();
        return Err(Error::TooLarge);
    }
    if !child.wait().is_ok_and(|s| s.success()) {
        return Err(Error::Unreachable);
    }
    serde_json::from_slice(&body).map_err(|_| Error::Unexpected)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_way_out_or_none() {
        let v4 = "Iface Destination Gateway\neth0 00000000 0102A8C0 0003\n";
        assert!(route(v4, ""));
        assert!(!route("Iface Destination\neth0 0002A8C0 0\n", ""));
        assert!(!route("", ""));
        let z = "0".repeat(32);
        assert!(route("", &format!("{z} 00 {z} 00 {z} 00 00 00 00 eth0")));
        assert!(!route("", &format!("{z} 00 {z} 00 {z} 00 00 00 00 lo")));
    }
}
