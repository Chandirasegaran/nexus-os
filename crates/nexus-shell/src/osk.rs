//! Desktop on-screen keyboard: layer surface state and virtual keyboard glue.

use crate::{
    app::{Data, Message},
    wayland,
};
use iced::{Element, window};
use nexus_motion::motion;
use nexus_ui::{
    motion::Appear,
    osk::{
        InputId, Key, KeyStyle, Osk, RepeatState, ResolvedKey, ShiftState, ShortcutTable,
        desktop_view, resolve_key,
    },
};
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Copy)]
pub enum Msg {
    Down(InputId, Key),
    Up(InputId, Key),
    RepeatTick,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UpOutcome {
    None,
    Hide,
    Action(String),
}

pub struct DesktopOsk {
    pub surface: window::Id,
    pub output: String,
    pub output_width: u32,
    pub height: u32,
    pub key_height: f32,
    pub state: Osk,
    pub appear: Appear,
    shortcuts: ShortcutTable,
    held: Vec<(InputId, Key, Option<u32>)>,
    chord_used: Vec<Key>,
    super_armed: bool,
    super_pending_start: bool,
    repeat: Option<(InputId, RepeatState)>,
    delay: Duration,
    interval: Duration,
}

fn repeat_timing(table: &nexus_config::toml::Table) -> (Duration, Duration) {
    let kb = table.get("keyboard");
    let delay = kb
        .and_then(|k| k.get("repeat_delay"))
        .and_then(|v| v.as_integer())
        .unwrap_or(300)
        .clamp(100, 2000) as u64;
    let rate = kb
        .and_then(|k| k.get("repeat_rate"))
        .and_then(|v| v.as_integer())
        .unwrap_or(30)
        .clamp(1, 100) as u64;
    (
        Duration::from_millis(delay),
        Duration::from_millis((1000 / rate).max(16)),
    )
}

pub fn surface_height(text_scale: f64, output_height: u32) -> (f32, u32) {
    let key_h = Osk::desktop_key_height(text_scale, output_height);
    (key_h, Osk::height(key_h).ceil() as u32)
}

impl DesktopOsk {
    pub fn open(
        surface: window::Id,
        output: String,
        output_size: (u32, u32),
        layout: &str,
        data: &Data,
        wl: Option<&wayland::Handle>,
    ) -> Self {
        let mut state = Osk::default();
        state.follow(layout);
        if let Some(wl) = wl
            && let Some(map) = state.compiled()
        {
            wl.send(wayland::Command::OskShow {
                keymap: map.keymap_text.clone(),
            });
            wl.send(wayland::Command::OskMods {
                mods: 0,
                group: state.active_group(),
            });
        }
        let table = nexus_config::load().table;
        let (key_height, height) = surface_height(data.settings.appearance.text_scale, output_size.1);
        let policy = nexus_ui::motion::policy(data.settings.appearance.reduce_motion);
        let (delay, interval) = repeat_timing(&table);
        Self {
            surface,
            output,
            output_width: output_size.0,
            height,
            key_height,
            state,
            appear: Appear::new(motion::MENU, policy),
            shortcuts: ShortcutTable::from_config(&table),
            held: Vec::new(),
            chord_used: Vec::new(),
            super_armed: false,
            super_pending_start: false,
            repeat: None,
            delay,
            interval,
        }
    }

    pub fn repeating(&self) -> bool {
        self.repeat.is_some()
    }

    pub fn follow_layout(&mut self, layout: &str, wl: Option<&wayland::Handle>) {
        self.state.follow(layout);
        self.send_mods(wl);
    }

    pub fn resize(&mut self, output_size: (u32, u32), text_scale: f64) -> Option<u32> {
        self.output_width = output_size.0;
        let (key_height, height) = surface_height(text_scale, output_size.1);
        self.key_height = key_height;
        if height != self.height {
            self.height = height;
            Some(height)
        } else {
            None
        }
    }

    pub fn sync_settings(
        &mut self,
        layout: &str,
        output_size: (u32, u32),
        text_scale: f64,
        wl: Option<&wayland::Handle>,
    ) -> Option<u32> {
        self.state.reload(layout);
        let table = nexus_config::load().table;
        (self.delay, self.interval) = repeat_timing(&table);
        self.shortcuts = ShortcutTable::from_config(&table);
        if let Some(wl) = wl
            && let Some(map) = self.state.compiled()
        {
            wl.send(wayland::Command::OskShow {
                keymap: map.keymap_text.clone(),
            });
        }
        self.send_mods(wl);
        self.resize(output_size, text_scale)
    }

    pub fn down(
        &mut self,
        input: InputId,
        key: Key,
        wl: Option<&wayland::Handle>,
    ) -> Option<String> {
        if self.held.iter().any(|(id, ..)| *id == input) {
            return None;
        }
        if matches!(key, Key::Hide | Key::Symbols) {
            self.super_armed = false;
            self.super_pending_start = false;
            if key == Key::Symbols {
                self.state.symbols = !self.state.symbols;
            }
            self.held.push((input, key, None));
            return None;
        }
        if key.is_modifier() {
            self.down_modifier(input, key, wl);
            return None;
        }
        self.super_armed = false;
        self.super_pending_start = false;
        for (_, held_key, _) in &self.held {
            if held_key.is_modifier() && !self.chord_used.contains(held_key) {
                self.chord_used.push(*held_key);
            }
        }
        if let Some(action) = self.shortcuts.lookup(&self.state, key).map(str::to_owned) {
            self.held.push((input, key, None));
            self.consume_unheld_oneshots();
            self.send_mods(wl);
            return Some(action);
        }
        let resolved = resolve_key(&self.state, key);
        let pressed_evdev = match &resolved {
            Some(ResolvedKey::Evdev { evdev, .. }) => Some(*evdev),
            _ => None,
        };
        if let Some(res) = &resolved {
            send_resolved(wl, res, true);
        }
        self.held.push((input, key, pressed_evdev));
        self.consume_unheld_oneshots();
        if let Some(res) = resolved {
            self.repeat = RepeatState::new(key, res, self.delay, self.interval, Instant::now())
                .map(|r| (input, r));
        }
        None
    }

    fn down_modifier(&mut self, input: InputId, key: Key, wl: Option<&wayland::Handle>) {
        if key == Key::Super {
            if !self.state.super_key {
                let alone = !self.held.iter().any(|(_, k, _)| *k != Key::Super);
                self.state.super_key = true;
                self.super_armed = alone;
                self.super_pending_start = false;
            } else {
                self.state.super_key = false;
                self.super_pending_start = std::mem::take(&mut self.super_armed);
            }
        } else {
            self.super_armed = false;
            self.super_pending_start = false;
            self.toggle_modifier(key);
        }
        self.chord_used.retain(|k| *k != key);
        self.held.push((input, key, None));
        self.send_mods(wl);
    }

    pub fn up(&mut self, input: InputId, key: Key, wl: Option<&wayland::Handle>) -> UpOutcome {
        let pos = self.held.iter().position(|(id, k, _)| *id == input && *k == key);
        let Some(pos) = pos else { return UpOutcome::None };
        let (_, _, evdev) = self.held.remove(pos);
        if self.repeat.as_ref().is_some_and(|(id, _)| *id == input) {
            self.repeat = None;
        }
        if key == Key::Hide {
            return UpOutcome::Hide;
        }
        if key.is_modifier() {
            if let Some(i) = self.chord_used.iter().position(|k| *k == key) {
                self.chord_used.remove(i);
                self.clear_modifier(key);
                self.send_mods(wl);
                if key == Key::Super {
                    self.super_armed = false;
                    self.super_pending_start = false;
                }
                return UpOutcome::None;
            }
            if key == Key::Super && std::mem::take(&mut self.super_pending_start) {
                return UpOutcome::Action("start".into());
            }
            return UpOutcome::None;
        }
        if let Some(evdev) = evdev
            && let Some(wl) = wl
        {
            wl.send(wayland::Command::OskKey {
                evdev,
                pressed: false,
                mods: self.mods_for_idle(),
                group: self.state.active_group(),
            });
        }
        UpOutcome::None
    }

    pub fn tick(&mut self, wl: Option<&wayland::Handle>) {
        let Some((_, rep)) = &mut self.repeat else {
            return;
        };
        if let Some(ResolvedKey::Evdev { evdev, mods, group }) = rep.poll(Instant::now())
            && let Some(wl) = wl
        {
            wl.send(wayland::Command::OskKey {
                evdev,
                pressed: false,
                mods,
                group,
            });
            wl.send(wayland::Command::OskKey {
                evdev,
                pressed: true,
                mods,
                group,
            });
        }
    }

    pub fn cleanup(&mut self, wl: Option<&wayland::Handle>) {
        self.repeat = None;
        let group = self.state.active_group();
        if let Some(wl) = wl {
            for (_, _, evdev) in self.held.drain(..) {
                if let Some(evdev) = evdev {
                    wl.send(wayland::Command::OskKey {
                        evdev,
                        pressed: false,
                        mods: 0,
                        group,
                    });
                }
            }
            wl.send(wayland::Command::OskHide);
        } else {
            self.held.clear();
        }
    }

    pub fn view<'a>(&'a self, data: &'a Data) -> Element<'a, Message> {
        let ui = data.ui.faded(self.appear.alpha());
        let style = KeyStyle::from_ui(ui);
        desktop_view(
            &self.state,
            style,
            self.key_height,
            self.output_width as f32,
            data.settings.appearance.text_scale,
            |id, key| Message::Osk(Msg::Down(id, key)),
            |id, key| Message::Osk(Msg::Up(id, key)),
        )
    }

    fn toggle_modifier(&mut self, key: Key) {
        match key {
            Key::Shift => self.state.tap_shift(),
            Key::Ctrl => self.state.tap_ctrl(),
            Key::Alt => self.state.tap_alt(),
            Key::Super => self.state.tap_super(),
            _ => {}
        }
    }

    fn clear_modifier(&mut self, key: Key) {
        match key {
            Key::Shift => self.state.shift = ShiftState::Off,
            Key::Ctrl => self.state.ctrl = false,
            Key::Alt => self.state.alt = false,
            Key::Super => self.state.super_key = false,
            _ => {}
        }
    }

    fn consume_unheld_oneshots(&mut self) {
        let held = |target: Key| self.held.iter().any(|(_, k, _)| *k == target);
        if self.state.shift == ShiftState::Once && !held(Key::Shift) {
            self.state.shift = ShiftState::Off;
        }
        if !held(Key::Ctrl) {
            self.state.ctrl = false;
        }
        if !held(Key::Alt) {
            self.state.alt = false;
        }
        if !held(Key::Super) {
            self.state.super_key = false;
        }
    }

    fn mods_for_idle(&self) -> u32 {
        let super_mask = self.state.compiled().map_or(0, |m| m.masks.super_key);
        self.state.mods_mask() & !super_mask
    }

    fn send_mods(&self, wl: Option<&wayland::Handle>) {
        if let Some(wl) = wl {
            wl.send(wayland::Command::OskMods {
                mods: self.mods_for_idle(),
                group: self.state.active_group(),
            });
        }
    }
}

fn send_resolved(wl: Option<&wayland::Handle>, res: &ResolvedKey, pressed: bool) {
    let Some(wl) = wl else { return };
    match *res {
        ResolvedKey::Evdev { evdev, mods, group } => {
            wl.send(wayland::Command::OskKey {
                evdev,
                pressed,
                mods,
                group,
            });
        }
        ResolvedKey::Unicode {
            codepoint,
            mods,
            restore_group,
        } if pressed => {
            wl.send(wayland::Command::OskUnicode {
                codepoint,
                mods,
                restore_group,
            });
        }
        ResolvedKey::Unicode { .. } => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use nexus_motion::Policy;

    fn test_osk() -> DesktopOsk {
        let mut state = Osk::default();
        let letters: Vec<Vec<(String, String)>> =
            ["1234567890-=", "qwertyuiop[]", "asdfghjkl;'\\", "`zxcvbnm,./"]
                .iter()
                .map(|r| {
                    r.chars()
                        .map(|c| (c.to_string(), c.to_uppercase().to_string()))
                        .collect()
                })
                .collect();
        state.set_letters_for_test("English (US)", letters, None);
        DesktopOsk {
            surface: window::Id::unique(),
            output: "winit".into(),
            output_width: 1280,
            height: 262,
            key_height: 46.0,
            state,
            appear: Appear::new(motion::MENU, Policy::Off),
            shortcuts: ShortcutTable::default(),
            held: Vec::new(),
            chord_used: Vec::new(),
            super_armed: false,
            super_pending_start: false,
            repeat: None,
            delay: Duration::from_millis(300),
            interval: Duration::from_millis(33),
        }
    }

    #[test]
    fn super_double_tap_opens_start_and_bound_chords_use_oneshots() {
        let mut osk = test_osk();
        // Tap Super twice with no key between -> opens start.
        assert_eq!(osk.down(InputId::Mouse, Key::Super, None), None);
        assert!(osk.state.super_key);
        assert_eq!(osk.up(InputId::Mouse, Key::Super, None), UpOutcome::None);
        assert_eq!(osk.down(InputId::Mouse, Key::Super, None), None);
        assert!(!osk.state.super_key);
        assert_eq!(
            osk.up(InputId::Mouse, Key::Super, None),
            UpOutcome::Action("start".into())
        );

        // Tap Super, then Ctrl, then Super -> no start; untap Ctrl to reset.
        osk.down(InputId::Mouse, Key::Super, None);
        osk.up(InputId::Mouse, Key::Super, None);
        osk.down(InputId::Mouse, Key::Ctrl, None);
        osk.up(InputId::Mouse, Key::Ctrl, None);
        osk.down(InputId::Mouse, Key::Super, None);
        assert_eq!(osk.up(InputId::Mouse, Key::Super, None), UpOutcome::None);
        osk.down(InputId::Mouse, Key::Ctrl, None);
        osk.up(InputId::Mouse, Key::Ctrl, None);
        assert!(!osk.state.ctrl);

        // Super then e -> bound to "files", clears Super.
        osk.down(InputId::Mouse, Key::Super, None);
        osk.up(InputId::Mouse, Key::Super, None);
        assert_eq!(
            osk.down(InputId::Mouse, Key::Char(1, 2), None),
            Some("files".into())
        );
        assert!(!osk.state.super_key);
        assert_eq!(osk.up(InputId::Mouse, Key::Char(1, 2), None), UpOutcome::None);

        // Super then Ctrl then o -> bound to "on-screen-keyboard", clears both.
        osk.down(InputId::Mouse, Key::Super, None);
        osk.up(InputId::Mouse, Key::Super, None);
        osk.down(InputId::Mouse, Key::Ctrl, None);
        osk.up(InputId::Mouse, Key::Ctrl, None);
        assert_eq!(
            osk.down(InputId::Mouse, Key::Char(1, 8), None),
            Some("on-screen-keyboard".into())
        );
        assert!(!osk.state.super_key && !osk.state.ctrl);
        assert_eq!(osk.up(InputId::Mouse, Key::Char(1, 8), None), UpOutcome::None);

        // Ctrl then c -> unbound, clears Ctrl, does not return an action.
        osk.down(InputId::Mouse, Key::Ctrl, None);
        osk.up(InputId::Mouse, Key::Ctrl, None);
        assert_eq!(osk.down(InputId::Mouse, Key::Char(3, 3), None), None);
        assert!(!osk.state.ctrl);
        assert_eq!(osk.up(InputId::Mouse, Key::Char(3, 3), None), UpOutcome::None);
    }

    #[test]
    fn cleanup_stops_repeat_and_clears_held_keys() {
        let mut osk = test_osk();
        osk.down(InputId::Mouse, Key::Back, None);
        assert!(osk.repeating());
        osk.cleanup(None);
        assert!(!osk.repeating());
        assert!(osk.held.is_empty());
    }
}
