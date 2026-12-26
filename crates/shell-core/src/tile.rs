//! The picture of a program that brings none: a coloured tile with the first
//! letter of its name. The letters are lines, so it needs no font.

/// Deep enough for white to read on each.
const COLOURS: [&str; 8] = [
    "#3b6fd4", "#8250c4", "#b8437a", "#c0503a", "#a8690f", "#3f8540", "#147d82", "#5a6478",
];

/// A to Z, then 0 to 9, on a grid 4 wide and 6 high.
const LETTERS: [&str; 36] = [
    "M0 6L2 0L4 6M0.8 4H3.2",
    "M0 0V6H2.5C4.5 6 4.5 3 2.5 3H0M2.5 3C4.3 3 4.3 0 2.5 0H0",
    "M4 1C3 -0.3 0 -0.3 0 3C0 6.3 3 6.3 4 5",
    "M0 0V6H1.5C4.8 6 4.8 0 1.5 0Z",
    "M4 0H0V6H4M0 3H3",
    "M4 0H0V6M0 3H3",
    "M4 1C3 -0.3 0 -0.3 0 3C0 6.3 3 6.3 4 5V3.5H2.3",
    "M0 0V6M4 0V6M0 3H4",
    "M0.8 0H3.2M2 0V6M0.8 6H3.2",
    "M3.5 0V4.5C3.5 6.5 0 6.5 0 4.5",
    "M0 0V6M4 0L0 3.5M1.3 2.4L4 6",
    "M0 0V6H4",
    "M0 6V0L2 3L4 0V6",
    "M0 6V0L4 6V0",
    "M2 0C-0.7 0 -0.7 6 2 6C4.7 6 4.7 0 2 0Z",
    "M0 6V0H2.5C4.5 0 4.5 3.2 2.5 3.2H0",
    "M2 0C-0.7 0 -0.7 6 2 6C4.7 6 4.7 0 2 0ZM2.5 4.5L4 6",
    "M0 6V0H2.5C4.5 0 4.5 3.2 2.5 3.2H0M2 3.2L4 6",
    "M4 0.8C3 -0.4 0 -0.3 0 1.5C0 3.5 4 2.5 4 4.5C4 6.3 1 6.4 0 5.2",
    "M0 0H4M2 0V6",
    "M0 0V4C0 6.7 4 6.7 4 4V0",
    "M0 0L2 6L4 0",
    "M0 0L1 6L2 2L3 6L4 0",
    "M0 0L4 6M4 0L0 6",
    "M0 0L2 3L4 0M2 3V6",
    "M0 0H4L0 6H4",
    "M2 0C-0.7 0 -0.7 6 2 6C4.7 6 4.7 0 2 0Z",
    "M0.8 1.2L2.3 0V6",
    "M0.2 1.3C0.8 -0.4 4 -0.4 4 1.7C4 3 2 4 0 6H4",
    "M0.3 0.6C2 -0.6 4 0 4 1.5C4 2.6 3 3 1.5 3C3 3 4 3.5 4 4.5C4 6.2 1.5 6.6 0 5.3",
    "M3 6V0L0 4H4",
    "M3.8 0H0.5L0.2 2.8C1.5 2 4 2.2 4 4.2C4 6.3 1.2 6.5 0 5.3",
    "M3.5 0.3C1 0 0 2 0 4C0 6.7 4 6.7 4 4.2C4 2 1 1.8 0 3.5",
    "M0 0H4L1.5 6",
    "M2 0C0 0 0 3 2 3C4 3 4 0 2 0ZM2 3C-0.7 3 -0.7 6 2 6C4.7 6 4.7 3 2 3Z",
    "M4 2.5C3 4.2 0 4 0 1.8C0 -0.7 4 -0.7 4 2C4 4 3 6 0.5 5.7",
];

/// The part of a window or menu entry id that says which program it is.
fn short(name: &str) -> &str {
    let name = name.strip_prefix("nexus-app-").unwrap_or(name);
    // "org.example.Thing" is Thing; "LocalSend 1.2" stays as it is.
    if name.contains(' ') {
        name
    } else {
        name.rsplit('.').next().unwrap_or(name)
    }
}

/// The tile for `name`, a name or an id.
pub fn svg(name: &str) -> String {
    let name = short(name);
    let first = name
        .chars()
        .find(char::is_ascii_alphanumeric)
        .map(|c| c.to_ascii_uppercase());
    let lines = match first {
        Some(c @ 'A'..='Z') => LETTERS[c as usize - 'A' as usize],
        Some(c @ '0'..='9') => LETTERS[26 + c as usize - '0' as usize],
        // A name in other letters: a ring.
        _ => LETTERS[14],
    };
    let hash = name
        .to_lowercase()
        .bytes()
        .fold(0u32, |h, b| h.wrapping_mul(31).wrapping_add(u32::from(b)));
    let colour = COLOURS[hash as usize % COLOURS.len()];
    format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"64\" height=\"64\" viewBox=\"0 0 64 64\">\
         <rect x=\"2\" y=\"2\" width=\"60\" height=\"60\" rx=\"14\" fill=\"{colour}\"/>\
         <path transform=\"translate(20 14) scale(6)\" d=\"{lines}\" fill=\"none\" stroke=\"#fff\" \
         stroke-width=\"0.85\" stroke-linecap=\"round\" stroke-linejoin=\"round\"/></svg>"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_letter_is_the_programs() {
        assert_eq!(svg("LocalSend"), svg("nexus-app-localsend"));
        assert!(svg("org.example.Thing").contains(LETTERS[19]));
        assert!(svg("7zip").contains(LETTERS[33]));
        assert!(svg("").contains("<svg"));
    }
}
