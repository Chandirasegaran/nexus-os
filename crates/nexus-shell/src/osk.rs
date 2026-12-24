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
        InputId, Key, KeyStyle, Osk, RepeatState, ResolvedKey, ShiftState, desktop_view,
        resolve_key,
    },
};
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Copy)]
pub enum Msg {
    Down(InputId, Key),
    Up(InputId, Key),
    RepeatTick,
}

pub struct DesktopOsk {
    pub surface: window::Id,
    pub output: String,
    pub height: u32,
    pub key_height: f32,
    pub state: Osk,
    pub appear: Appear,
    held: Vec<(InputId, Key, Option<u32>)>,
    chord_used: Vec<Key>,
    repeat: Option<(InputId, RepeatState)>,
    delay: Duration,
    interval: Duration,
}

fn repeat_timing() -> (Duration, Duration) {
    let table = nexus_config::load().table;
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
        output_height: u32,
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
        let (key_height, height) = surface_height(data.settings.appearance.text_scale, output_height);
        let policy = nexus_ui::motion::policy(data.settings.appearance.reduce_motion);
        let (delay, interval) = repeat_timing();
        Self {
            surface,
            output,
            height,
            key_height,
            state,
            appear: Appear::new(motion::MENU, policy),
            held: Vec::new(),
            chord_used: Vec::new(),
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

    pub fn sync_settings(
        &mut self,
        layout: &str,
        output_height: u32,
        text_scale: f64,
        wl: Option<&wayland::Handle>,
    ) -> Option<u32> {
        self.state.reload(layout);
        (self.delay, self.interval) = repeat_timing();
        if let Some(wl) = wl
            && let Some(map) = self.state.compiled()
        {
            wl.send(wayland::Command::OskShow {
                keymap: map.keymap_text.clone(),
            });
        }
        self.send_mods(wl);
        let (key_height, height) = surface_height(text_scale, output_height);
        self.key_height = key_height;
        if height != self.height {
            self.height = height;
            Some(height)
        } else {
            None
        }
    }

    pub fn down(&mut self, input: InputId, key: Key, wl: Option<&wayland::Handle>) {
        if self.held.iter().any(|(id, ..)| *id == input) {
            return;
        }
        if key == Key::Hide {
            self.held.push((input, key, None));
            return;
        }
        if key == Key::Symbols {
            self.state.symbols = !self.state.symbols;
            self.held.push((input, key, None));
            return;
        }
        if key.is_modifier() {
            self.toggle_modifier(key);
            self.chord_used.retain(|k| *k != key);
            self.held.push((input, key, None));
            self.send_mods(wl);
            return;
        }
        for (_, held_key, _) in &self.held {
            if held_key.is_modifier() && !self.chord_used.contains(held_key) {
                self.chord_used.push(*held_key);
            }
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
    }

    /// Returns `true` when the user released the Hide key.
    pub fn up(&mut self, input: InputId, key: Key, wl: Option<&wayland::Handle>) -> bool {
        let pos = self.held.iter().position(|(id, k, _)| *id == input && *k == key);
        let Some(pos) = pos else { return false };
        let (_, _, evdev) = self.held.remove(pos);
        if self.repeat.as_ref().is_some_and(|(id, _)| *id == input) {
            self.repeat = None;
        }
        if key == Key::Hide {
            return true;
        }
        if key.is_modifier() {
            if let Some(i) = self.chord_used.iter().position(|k| *k == key) {
                self.chord_used.remove(i);
                self.clear_modifier(key);
                self.send_mods(wl);
            }
            return false;
        }
        if let Some(evdev) = evdev
            && let Some(wl) = wl
        {
            wl.send(wayland::Command::OskKey {
                evdev,
                pressed: false,
                mods: self.state.mods_mask(),
                group: self.state.active_group(),
            });
        }
        false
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

    fn send_mods(&self, wl: Option<&wayland::Handle>) {
        if let Some(wl) = wl {
            wl.send(wayland::Command::OskMods {
                mods: self.state.mods_mask(),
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
