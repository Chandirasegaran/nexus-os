//! RDP sends keys by their place, as PC scancodes; the kernel's codes are the
//! same numbers for the main block and different ones for the rest.

pub fn code(scancode: u8, extended: bool) -> Option<u32> {
    if !extended {
        // Escape to F12, and the key left of Z on European keyboards.
        return (1..=0x58).contains(&scancode).then_some(scancode.into());
    }
    Some(match scancode {
        0x10 => 165, // previous track
        0x19 => 163, // next track
        0x1C => 96,  // keypad Enter
        0x1D => 97,  // right Ctrl
        0x20 => 113, // mute
        0x22 => 164, // play or pause
        0x24 => 166, // stop
        0x2E => 114, // quieter
        0x30 => 115, // louder
        0x35 => 98,  // keypad /
        0x37 => 99,  // Print Screen
        0x38 => 100, // AltGr
        0x47 => 102, // Home
        0x48 => 103, // up
        0x49 => 104, // Page Up
        0x4B => 105, // left
        0x4D => 106, // right
        0x4F => 107, // End
        0x50 => 108, // down
        0x51 => 109, // Page Down
        0x52 => 110, // Insert
        0x53 => 111, // Delete
        0x5B => 125, // left Win
        0x5C => 126, // right Win
        0x5D => 127, // Menu
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    #[test]
    fn letters_arrows_and_win_keys() {
        assert_eq!(super::code(0x1E, false), Some(30)); // A
        assert_eq!(super::code(0x48, true), Some(103));
        assert_eq!(super::code(0x5B, true), Some(125));
        assert_eq!(super::code(0x00, false), None);
        assert_eq!(super::code(0x7F, true), None);
    }
}
