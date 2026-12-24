//! The parts of the Task Manager that need no window: what the kernel says
//! about the machine and its processes, and what can be done to them.
#![forbid(unsafe_code)]

pub mod act;
pub mod group;
pub mod machine;
pub mod proc;
pub mod startup;
pub mod units;

/// Text from other programs, safe to show: control characters and the marks
/// that turn text around become visible signs.
pub fn clean(s: &str) -> String {
    s.chars()
        .take(400)
        .map(|c| match c {
            '\0'..='\x1f' => char::from_u32(0x2400 + u32::from(c)).unwrap_or('?'),
            '\x7f' => '\u{2421}',
            '\u{80}'..='\u{9f}' | '\u{2028}'..='\u{202e}' | '\u{2066}'..='\u{2069}' => '\u{FFFD}',
            c => c,
        })
        .collect()
}
