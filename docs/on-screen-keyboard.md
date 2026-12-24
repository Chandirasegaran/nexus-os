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
  `Space`, `Hide`, and `Backspace` + arrow keys that repeat while held.
- **Touch & mouse:** Custom `KeyCap` widgets track mouse presses and
  independent `touch::Finger` slots so two fingers on two keys register as two
  keys (and holding a modifier with one finger while typing with another works).
- **Triggers:** Quick Settings `"Keyboard"` tile (off by default), shortcut
  `Super+Ctrl+O`, and `nexus-msg action on-screen-keyboard`.
- **Security:** Types through `zwp_virtual_keyboard_v1`, which `nexus-comp`
  restricts to unsandboxed clients and blocks whenever the screen is locked or
  the secure password prompt is open.
- **Auto-show on text field touch:** Not included because `nexus-comp` and
  Smithay's `zwp_text_input_v3` state do not track whether a text field was
  focused by touch rather than by mouse click.
