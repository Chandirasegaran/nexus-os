//! Quick Settings / Control Center state engine for NexusOS.

use shell_core::theme::Appearance;

#[derive(Debug, Clone)]
pub struct ControlCenterState {
    pub wifi: bool,
    pub bluetooth: bool,
    pub airplane_mode: bool,
    prev_wifi: bool,
    prev_bt: bool,
    pub night_light: bool,
    pub appearance: Appearance,
    pub volume: u8,
    pub muted: bool,
    pub brightness: u8,
    pub accent_hex: String,
}

impl Default for ControlCenterState {
    fn default() -> Self {
        Self {
            wifi: true,
            bluetooth: true,
            airplane_mode: false,
            prev_wifi: true,
            prev_bt: true,
            night_light: false,
            appearance: Appearance::Dark,
            volume: 72,
            muted: false,
            brightness: 100,
            accent_hex: "#f4c430".into(),
        }
    }
}

impl ControlCenterState {
    pub fn set_volume(&mut self, value: u8) {
        self.volume = value.min(100);
        if self.volume > 0 {
            self.muted = false;
        }
    }

    pub fn toggle_mute(&mut self) {
        self.muted = !self.muted;
    }

    pub fn effective_volume(&self) -> u8 {
        if self.muted { 0 } else { self.volume }
    }

    /// Clamps brightness to 15..=100 so users can never accidentally turn the screen completely black.
    pub fn set_brightness(&mut self, value: u8) {
        self.brightness = value.clamp(15, 100);
    }

    pub fn toggle_airplane_mode(&mut self) {
        self.airplane_mode = !self.airplane_mode;
        if self.airplane_mode {
            self.prev_wifi = self.wifi;
            self.prev_bt = self.bluetooth;
            self.wifi = false;
            self.bluetooth = false;
        } else {
            self.wifi = self.prev_wifi;
            self.bluetooth = self.prev_bt;
        }
    }

    pub fn toggle_appearance(&mut self) {
        self.appearance = match self.appearance {
            Appearance::Dark => Appearance::Light,
            Appearance::Light => Appearance::Dark,
        };
    }

    pub fn set_accent(&mut self, hex: &str) -> bool {
        let valid = hex.len() == 7
            && hex.starts_with('#')
            && hex[1..].chars().all(|c| c.is_ascii_hexdigit());
        if valid {
            self.accent_hex = hex.to_lowercase();
        }
        valid
    }
}

#[cfg(test)]
#[allow(clippy::field_reassign_with_default)] // reads better step by step
mod tests {
    use super::*;

    #[test]
    fn volume_and_brightness_clamping() {
        let mut cc = ControlCenterState::default();
        cc.set_volume(200);
        assert_eq!(cc.volume, 100);
        cc.toggle_mute();
        assert_eq!(cc.effective_volume(), 0);
        cc.set_volume(45);
        assert!(!cc.muted);
        assert_eq!(cc.effective_volume(), 45);

        cc.set_brightness(0);
        assert_eq!(cc.brightness, 15);
        cc.set_brightness(255);
        assert_eq!(cc.brightness, 100);
    }

    #[test]
    fn airplane_mode_saves_and_restores_radios() {
        let mut cc = ControlCenterState::default();
        cc.bluetooth = false; // user had BT off
        cc.toggle_airplane_mode();
        assert!(!cc.wifi && !cc.bluetooth && cc.airplane_mode);
        cc.toggle_airplane_mode();
        assert!(cc.wifi && !cc.bluetooth && !cc.airplane_mode);
    }

    #[test]
    fn accent_validation() {
        let mut cc = ControlCenterState::default();
        assert!(cc.set_accent("#A78BFA"));
        assert_eq!(cc.accent_hex, "#a78bfa");
        assert!(!cc.set_accent("red"));
        assert!(!cc.set_accent("#zzzzzz"));
        assert_eq!(cc.accent_hex, "#a78bfa");
    }

    #[test]
    fn toggle_appearance_and_zero_volume_stays_muted() {
        let mut cc = ControlCenterState::default();
        assert_eq!(cc.appearance, Appearance::Dark);
        cc.toggle_appearance();
        assert_eq!(cc.appearance, Appearance::Light);
        cc.toggle_mute();
        cc.set_volume(0);
        assert!(cc.muted);
    }
}
