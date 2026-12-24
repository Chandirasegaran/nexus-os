# Touch screens and turned screens

Touch input, tablet pens, edge swipes, multi-finger touch gestures, and
per-monitor rotation are handled in `nexus-comp` (`touch.rs`, `input.rs`,
`input_touch.rs`, `monitors.rs`), `nexus-config`, `nexus-ipc`, `nexus-system`,
`nexus-shell`, and `nexus-settings`.

## Touch and pen mapping

- **Output choice:** An absolute touch or pen device belongs to one monitor:
  the output libinput names for the device (`output_name()`), else the built-in
  panel (`eDP`, `LVDS`, `DSI`), else the first monitor.
- **Coordinates:** Normalized device coordinates follow that output's
  position, fractional scale, and rotation (`transform`), clamped inside its
  desktop rectangle.

## Multi-finger touch gestures

- Three or four fingers landing within 300 ms of the first finger cancel the
  program's active touch (`wl_touch.cancel`) and drive `gestures::Recognizer`
  live from the centroid of the active fingers.
- Once the gesture ends when fewer than three fingers remain, remaining
  fingers stay ignored until all fingers lift.
- The three-finger gesture toggles (`[gestures]` in Settings → Touchpad and
  mouse) apply to both touchpads and touch screens. One or two fingers always
  stay with the program.

## Edge swipes

- Starting with one finger within 12 px of a screen edge and moving 16 px
  inward triggers:
  - Right edge: Quick settings (`quick-settings`)
  - Left edge: Overview
  - Bottom edge: Start menu (`start`, disabled while `nexus-keyboard` is open on
    that monitor)
- A tap or parallel move within 16 px replays the held `down` + `frame` +
  `motion`/`up` to the program so edge taps are never lost.
- Edge swipes are off while a window is full screen, while locked, or while
  the secure password prompt is open.
- Configured by `[touch] edge_swipes` in `settings.toml` (default `true`),
  shown in Settings → Touchpad and mouse when a touch screen is present (or
  when no compositor reports otherwise).

## Turning screens

- Each monitor has a `transform`: `"normal"`, `"90"`, `"180"`, or `"270"`,
  configured in `[outputs."<name>"]`, `OutputSetting`, `OutputInfo`, and
  Settings → Display → **Orientation** (*Landscape*, *Portrait*, *Landscape
  upside down*, *Portrait other way*, using the 15-second *Keep this?* undo).
- Work areas, floating window clamping, lock surfaces, pointers, touches,
  night light, intro animation, `wlr-screencopy` (`grim`), and
  `ext-image-copy-capture-v1` all follow the turned output size and transform.

## Smoke test

`tools/dev/smoke/touch.sh` exercises synthetic touch (`TestInput`) and a
90-degree turned monitor under `winit`, checking taps, edge taps, three-finger
workspace switching, edge swipes, lock-screen isolation, Settings, rotated
button hits, and `grim` output dimensions (`800x1280`).
