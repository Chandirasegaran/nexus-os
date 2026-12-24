# On-screen keyboard

The desktop on-screen keyboard (`nexus-shell` + `nexus-ui::osk`) shares its
key definitions, XKB layout reading, and keycap drawing with the lock and
login screens (`nexus-auth`).

## Behaviour

- **Surface:** A `Layer::Top` layer-shell surface (`nexus-keyboard`) anchored
  along the bottom of the active monitor with `KeyboardInteractivity::None`
  and `exclusive_zone` equal to its height, so maximized and snapped windows
  resize above it and regain their height when hidden.
- **Zero cost when hidden:** While hidden, no layer surface, virtual keyboard
  object, timer, or frame exists.
- **Keys & modifiers:** Letters follow the active XKB layout (including Tamil),
  with `?123` for numbers and signs, `Shift` (once on first tap, locked on a
  second tap), one-shot `Ctrl`, `Alt`, and `Super`, `Esc`, `Tab`, `Enter`,
  `Space`, `Hide`, and `Backspace` + arrow keys that repeat while held. Non-letter
  control keys (`Esc`, `Tab`, `Back`, `Enter`, `Shift`, `Ctrl`, `Super`, `Alt`,
  `?123`, `Hide`, and arrows) use a quieter keycap face (`surface`) than letters
  and `Space` (`panel`), in both dark and light themes. On narrow screens where
  keys would shrink below 44 px, fewer keys are shown per row with signs
  placed behind `?123`.
- **Shortcuts & Super:** When a key goes down while `Ctrl`, `Alt`, or `Super` is
  active, the shell looks the chord up in the active shortcut bindings
  (`DEFAULTS` plus `[bindings]` in `settings.toml`, using the first layout's
  physical key names). Bound chords run through the compositor's `Action` IPC,
  consume one-shot modifiers, and send nothing to the focused program; unbound
  chords (such as `Ctrl+C`) still reach the program. Tapping `Super` twice with
  no key between opens the Start menu, and `Super` alone never reaches a
  program. `Alt+Tab` / `Alt+Shift+Tab` (`switch-next` / `switch-previous`) are
  excluded from on-screen keyboard shortcut dispatch because the window switcher
  stays open until a physical `Alt` key release.
- **Touch & mouse:** Custom `KeyCap` widgets track mouse presses and
  independent `touch::Finger` slots so two fingers on two keys register as two
  keys (and holding a modifier with one finger while typing with another works).
- **Triggers:** the `"Keyboard"` tile of the quick settings (one to add: the pencil, "More tiles"), shortcut
  `Super+Ctrl+O`, and `nexus-msg action on-screen-keyboard`.
- **Security:** Types through `zwp_virtual_keyboard_v1`, which `nexus-comp`
  restricts to unsandboxed clients and blocks whenever the screen is locked or
  the secure password prompt is open. On a compositor `Guarded` event (screen
  locked or secure password prompt open), `nexus-shell` immediately hides the
  on-screen keyboard, stops key repeat, and releases any held keys so nothing
  keeps typing after unlocking.
- **Auto-show on text field touch:** Not included because `nexus-comp` and
  Smithay's `zwp_text_input_v3` state do not track whether a text field was
  focused by touch rather than by mouse click.
