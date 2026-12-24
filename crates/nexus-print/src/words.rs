//! What a person reads: states, supplies, paper sizes, page ranges.

use crate::{Marker, Printer};

/// The printer in a few words.
pub fn state(p: &Printer) -> String {
    let trouble = p.reasons.iter().find_map(|r| reason(r));
    let base = match p.state {
        3 => "Ready",
        4 => "Printing",
        5 => "Paused",
        _ => "Not known",
    };
    match trouble {
        // A paused queue is said by its state already.
        Some("Paused") => "Paused".into(),
        Some(t) if p.state == 3 => t.into(),
        Some(t) => format!("{base}: {t}"),
        None => base.into(),
    }
}

/// One of the `printer-state-reasons`, when it is worth saying.
pub fn reason(r: &str) -> Option<&'static str> {
    let r = r
        .trim_end_matches("-error")
        .trim_end_matches("-warning")
        .trim_end_matches("-report");
    Some(match r {
        "media-empty" | "media-needed" => "Out of paper",
        "media-low" => "Little paper left",
        "media-jam" => "Paper jam",
        "toner-empty" | "marker-supply-empty" => "Ink or toner empty",
        "toner-low" | "marker-supply-low" => "Ink or toner low",
        "cover-open" | "door-open" | "interlock-open" => "A cover is open",
        "offline" | "shutdown" | "connecting-to-device" | "timed-out" => "Not reachable",
        "paused" | "moving-to-paused" => "Paused",
        "output-area-full" => "The tray for printed pages is full",
        "marker-waste-full" | "waste-full" => "The waste box is full",
        _ => return None,
    })
}

/// The level of one supply, or `None` when the printer does not say.
pub fn supply(m: &Marker) -> Option<String> {
    let name = if m.name.is_empty() { "Ink" } else { &m.name };
    m.level.map(|l| format!("{name} {l} %"))
}

/// The name of a paper size from its PWG keyword.
pub fn paper(media: &str) -> String {
    let mut parts = media.split('_');
    let class = parts.next().unwrap_or("");
    let name = parts.next().unwrap_or(media);
    match (class, name) {
        ("iso", n) if n.len() < 4 => n.to_uppercase(),
        ("jis", n) => format!("JIS {}", n.to_uppercase()),
        (_, "letter") => "Letter".into(),
        (_, "legal") => "Legal".into(),
        (_, "executive") => "Executive".into(),
        (_, "index-4x6") => "4 \u{d7} 6 in".into(),
        (_, "5x7") => "5 \u{d7} 7 in".into(),
        _ => {
            let mut n = name.replace('-', " ");
            if let Some(first) = n.get_mut(0..1) {
                first.make_ascii_uppercase();
            }
            n
        }
    }
}

/// Width and height in millimetres, from a PWG keyword such as
/// `iso_a4_210x297mm`.
pub fn paper_size(media: &str) -> Option<(f64, f64)> {
    let size = media.rsplit('_').next()?;
    let (size, unit) = if let Some(s) = size.strip_suffix("mm") {
        (s, 1.0)
    } else {
        (size.strip_suffix("in")?, 25.4)
    };
    let (w, h) = size.split_once('x')?;
    let (w, h): (f64, f64) = (w.parse().ok()?, h.parse().ok()?);
    let mm = |v: f64| (v * unit * 10.0).round() / 10.0;
    (w > 0.0 && h > 0.0 && w < 10_000.0 && h < 100_000.0).then(|| (mm(w), mm(h)))
}

/// "1-3, 5" as ranges from 1, in order and without overlaps. `None` when it
/// is not that.
pub fn page_ranges(text: &str) -> Option<Vec<(u32, u32)>> {
    let mut out = Vec::new();
    for part in text.split(',').map(str::trim).filter(|p| !p.is_empty()) {
        let (a, b) = part.split_once('-').unwrap_or((part, part));
        let (a, b): (u32, u32) = (a.trim().parse().ok()?, b.trim().parse().ok()?);
        if a == 0 || b < a || b > 100_000 || out.len() >= 64 {
            return None;
        }
        out.push((a, b));
    }
    out.sort_unstable();
    let mut merged: Vec<(u32, u32)> = Vec::new();
    for (a, b) in out {
        match merged.last_mut() {
            Some(last) if a <= last.1 + 1 => last.1 = last.1.max(b),
            _ => merged.push((a, b)),
        }
    }
    (!merged.is_empty()).then_some(merged)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn papers_pages_and_states() {
        assert_eq!(paper("iso_a4_210x297mm"), "A4");
        assert_eq!(paper("na_letter_8.5x11in"), "Letter");
        assert_eq!(paper("na_number-10_4.125x9.5in"), "Number 10");
        assert_eq!(paper_size("iso_a4_210x297mm"), Some((210.0, 297.0)));
        assert_eq!(paper_size("na_letter_8.5x11in"), Some((215.9, 279.4)));
        assert_eq!(paper_size("odd"), None);
        assert_eq!(page_ranges("5, 1-3,4"), Some(vec![(1, 5)]));
        assert_eq!(page_ranges("2,7-9"), Some(vec![(2, 2), (7, 9)]));
        assert_eq!(page_ranges("3-1"), None);
        assert_eq!(page_ranges("0"), None);
        assert_eq!(page_ranges(""), None);
        assert_eq!(reason("media-empty-error"), Some("Out of paper"));
        assert_eq!(reason("none"), None);
    }
}
