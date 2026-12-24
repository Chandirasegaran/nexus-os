//! Shared on-screen keyboard: pure layout, modifier, and key-repeat logic
//! without any iced types, plus XKB keymap reading shared by the lock screen
//! and the desktop shell.

pub mod layout;
pub mod view;

pub use layout::{
    Cap, CompiledMap, GAP, Key, MIN_KEY_HEIGHT, ModMasks, Osk, PAD, ROWS, RepeatState,
    ResolvedKey, SIGNS, ShiftState, read_keymap, resolve_key, symbol_rows,
};
pub use view::{InputId, KeyStyle, desktop_view, lock_view};
