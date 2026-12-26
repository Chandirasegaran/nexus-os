//! Num Lock at start: on, unless the settings say no or it would turn letters
//! into numbers.

use crate::state::Nexus;
use smithay::{input::keyboard::KeyboardTarget as _, utils::SERIAL_COUNTER};

/// `chassis` kinds of the firmware that are carried about with a keyboard of
/// their own: portable, laptop, notebook, sub notebook, convertible,
/// detachable.
const LAPTOPS: [u32; 6] = [8, 9, 10, 14, 31, 32];
/// A built-in screen narrower than this, in mm, has no room for a number block
/// beside the letters (15.6 inch is 344 mm wide, 14 inch 310).
const NARROW_MM: i32 = 335;

/// Whether Num Lock may be switched on. A keyboard with its number block on the
/// letter keys cannot be told apart from any other: the keyboard does that
/// itself, when it sees the light's state. So this goes by the machine: a small
/// laptop with no keyboard plugged in has no number block anyway, and may have
/// the hidden one.
pub fn safe(chassis: Option<u32>, screen_mm: Option<i32>, external: bool) -> bool {
    external
        || !chassis.is_some_and(|c| LAPTOPS.contains(&c))
        || screen_mm.is_some_and(|w| w >= NARROW_MM)
}

pub fn chassis() -> Option<u32> {
    std::fs::read_to_string("/sys/class/dmi/id/chassis_type")
        .ok()?
        .trim()
        .parse()
        .ok()
}

impl Nexus {
    /// Switch Num Lock, with its light, and tell the focused program. No
    /// notice: nobody pressed a key.
    pub fn set_locks(&mut self, caps: bool, num: bool) {
        let Some(keyboard) = self.seat.get_keyboard() else {
            return;
        };
        let mut mods = keyboard.modifier_state();
        if (mods.caps_lock, mods.num_lock) != (caps, num) {
            (mods.caps_lock, mods.num_lock) = (caps, num);
            keyboard.set_modifier_state(mods);
            if let Some(focus) = keyboard.current_focus() {
                let seat = self.seat.clone();
                let mods = keyboard.modifier_state();
                focus.modifiers(&seat, self, mods, SERIAL_COUNTER.next_serial());
            }
        }
        let leds = keyboard.led_state();
        crate::backend::drm::set_leds(self, leds);
        self.ipc
            .locks_quietly(leds.caps == Some(true), leds.num == Some(true));
    }

    /// At start: on, where the settings and the machine allow.
    pub fn start_num_lock(&mut self) {
        if !self.config.keyboard.num_lock_at_start() {
            return;
        }
        // Only on a real machine is there a keyboard to get wrong.
        if !self.nested {
            let screen = self
                .screens
                .iter()
                .find(|s| {
                    let name = s.name();
                    ["eDP", "LVDS", "DSI"].iter().any(|p| name.starts_with(p))
                })
                .map(|s| s.output.physical_properties().size.w)
                .filter(|w| *w > 0);
            let external = crate::backend::drm::external_keyboard(self);
            if !safe(chassis(), screen, external) {
                tracing::info!("Num Lock left off: a small laptop's own keyboard");
                return;
            }
        }
        let caps = self
            .seat
            .get_keyboard()
            .is_some_and(|k| k.modifier_state().caps_lock);
        self.set_locks(caps, true);
    }

    pub fn num_lock(&self) -> bool {
        self.seat
            .get_keyboard()
            .is_some_and(|k| k.modifier_state().num_lock)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_small_laptop_alone_keeps_num_lock_off() {
        // A desk computer, a virtual machine, and one that says nothing.
        for chassis in [Some(3), Some(1), None] {
            assert!(safe(chassis, None, false));
        }
        // 12 and 14 inch laptops.
        assert!(!safe(Some(10), Some(260), false));
        assert!(!safe(Some(9), Some(309), false));
        // A screen that does not say its size may be a small one.
        assert!(!safe(Some(10), None, false));
        // 15.6 inch, and any laptop with a keyboard plugged in.
        assert!(safe(Some(10), Some(344), false));
        assert!(safe(Some(10), Some(260), true));
    }
}
