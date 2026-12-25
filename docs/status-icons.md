# Status icons and on-screen notices

Chosen by the user on 23 December 2026. Everything is drawn in Rust
(`nexus-ui` glyphs, tiny-skia); no image files. All status icons share one
24 x 24 box, so they look the same size beside each other.

## Battery ("Solid")

- Body `x 1, y 6.5, 19.5 x 11`, radius 3.5, ink at 30%; cap at the right, ink
  at 55%. The fill is the same shape clipped to the level, at least 4 wide.
- A symbol sits on top with a clear gap of about 1.8 around it (cut out of the
  battery, not painted, so it works on any bar colour). Paths are around 0,0:

| State | Fill (dark bar / light bar) | Symbol | Place |
|---|---|---|---|
| normal, full | ink | none | |
| 20% or less | `#FF7A66` / `#C93A28` | none | |
| charging | `#4CD07D` / `#1B7F43` | bolt, in ink | middle: 10.5, 12, scale 1 |
| battery saver | `#F5A623` / `#A86200` | leaf, fill colour | low right: 18, 16.5, scale 0.72 |
| held at the 80% limit | green as charging | plug, fill colour | low right |
| performance mode | `#6CB2FF` / `#1D63C4` | two up arrows, fill colour | low right |

- bolt `M2-8.5L-5.5 1.2H-.8L-2 8.5 5.5-1.6H.8z`
- leaf `M-6.5 5.5C-8.5-3-2-7.5 7-7.5 8 1.5 3 7.5-4 5.2z`, stem `M-7 8L-4.5 5`
  (1.8 wide), vein `M-6.8 8L3-3.5` (1.4 wide, bar colour)
- plug `M-3-7.5v4M3-7.5v4` (2.2), `M-5.5-3.5h11V0a5.5 5.5 0 0 1-11 0z`, `M0 5v3` (2.2)
- arrows `M-5.5-.5L0-6 5.5-.5M-5.5 6L0 .5 5.5 6` (stroke 3)
- When several apply: charging, limit, low, saver, performance.
- Percent (Settings and the panel): **off**, **inside**, **next to**. Inside
  needs a wider body (24 x 13, number 10 bold); the symbol then sits at the
  right end. The number changes ink where the fill ends. Contrast 4.5:1.
- Charging: the fill breathes slowly, only while the panel is open or for a few
  seconds after plugging in. An idle desktop draws nothing.

## Wi-Fi and Ethernet ("Line")

Stroke 1.8, round ends. Wi-Fi: dot 12, 18.5 r 1.7 and arcs of radius 5.5, 9.8
and 14 around 12, 19 (90 degrees); parts beyond the strength at 28%. Ethernet:
box `3,4 18x16 r3.5`, socket `M7 16v-5h2.5V8.5h5V11H17v5`, pins at 9.5, 12, 14.5.
States: strengths, connecting (parts light up in turn), no internet (amber
exclamation mark low right), on but not connected (Wi-Fi: all of it equally
faint, with a bright cross low right), off or unplugged (slash with a gap).

## On-screen notices (OSDs)

One pill, never a stack: a new notice changes the one that is showing.
It takes no keyboard focus and lets clicks through. It shows on the screen in
use, also over full screen apps, 1.5 s (charger 2.5 s) after the last change.

| Notice | Place | Content and motion |
|---|---|---|
| Volume | bottom middle | speaker whose waves grow with the level; the bar springs to the value while the key is held; a small bump at 0 and 100 |
| Output muted | bottom middle | the slash draws itself across the speaker; the bar goes grey |
| Brightness | bottom middle | the sun's rays grow and turn with the level; same bar |
| Microphone muted, on | bottom middle | slash draws or leaves; "Microphone off", "Microphone on" |
| Caps Lock, Num Lock | bottom middle | a rounded square with an A or a 1 fills or empties; "Caps Lock on", "Caps Lock off" |
| Aeroplane mode | bottom middle | the plane flies in from the left when on, out to the right when off |
| Charger connected | **top middle** | the pill grows out of the top edge; the bolt drops in, the battery fills from 0 to the level; "Charging, 64%" and the time to full, or "Held at 80%" |
| Charger removed | **top middle** | the bolt leaves; "On battery, 64%" and the time left |

- A text notice is as wide as its longest line: 18 px, icon 32, gap 14, text,
  22 px. No empty space at the right. Only volume and brightness are fixed (300).
- A text notice is as wide as its words (18 px, the 32 px icon, 14 px, the
  longest line, 22 px), at most 420 px, then an ellipsis. Volume and brightness
  stay 300 px wide.
- Springs from `nexus-motion`, at the screen's own refresh rate; with reduced
  motion everything just fades.
- Caps Lock and Num Lock come from the compositor's keyboard state, so any
  keyboard and any program counts, but not the state at login.
- Aeroplane mode, microphone and brightness also show when changed by a
  hardware key the firmware handles itself (watch rfkill, PipeWire and the
  backlight), but not when changed in the open quick settings panel.
- Text is also given to screen readers. Each notice can be turned off in
  Settings; sounds follow the sound settings.
- Tests: every notice by its real key or a fake source, a picture of each at the
  start, middle and end, 0 frames after it is gone.

## Quick settings panel (user, 23 December 2026)

- **Brightness row like the volume row:** the animated sun of the brightness
  notice sits left of the slider, the percent right above it.
- **One slider for each screen** when more than one can be dimmed: the laptop
  screen ("Built-in screen") by its backlight, outside monitors by DDC/CI, each
  under its own name (two of the same name get a number). With more than two,
  the first is shown and the rest open on a sub-page, like the speakers.
- **"All screens together"**, a switch under the sliders, off by default: moving
  one slider moves the others by the same share of their range. Kept in Settings.
- A monitor without DDC/CI gets no slider; its row on the Screens page says that
  it can only be dimmed with its own buttons. Never a slider that does nothing.
- DDC/CI is slow: send at most one value at a time and only the newest, never
  block the panel, read the value once when a monitor appears. No polling.
- Brightness keys change the screen the pointer is on; the notice shows there.
- Access: `i2c-dev` loaded, the seat's user may use the monitors' i2c buses only
  (udev `uaccess` rule), no root helper that takes free commands.
- **Every tile has an icon**, not only Do not disturb, from the same Line set.

### Tiles: icons, edit and rearrange (like Android)

- Icon left of the name, one Line set in the 24 x 24 box, for: Wi-Fi, Ethernet,
  Bluetooth, hotspot, aeroplane mode, Do not disturb, dark mode, night light,
  power mode, VPN, screens, cast, screen recording, microphone, keyboard light,
  80% limit, battery saver. On and off differ by shape or fill, not only by the
  tile's colour. A change plays its short animation once.
- **Edit:** a pencil button at the panel's lower edge, or a long press or right
  click on a tile. The panel shows "Your tiles" and below it "More tiles".
- **Drag to rearrange:** the tile lifts and follows the pointer or finger, the
  others spring aside, and it settles where it is dropped. Dragging between the
  two parts adds or removes; so does the + or - in the tile's corner.
- **Two sizes:** wide (icon, name, state) and small (icon only, two in the place
  of one), changed with the handle at the tile's edge.
- **Done** and **Reset** (asks first). Esc ends editing and keeps the changes.
  While editing, a tile does not switch anything.
- Keyboard: arrows choose, Space picks up and puts down, arrows move, Delete
  removes, + adds. Each move is read out by screen readers.
- Saved at once under `[quick_settings] tiles` in `settings.toml` as an ordered
  list of name and size. Unknown names are kept but not shown; a tile whose
  hardware is missing is hidden and keeps its place. New tiles of an update
  appear under "More tiles" and never move the user's own.
- At least one tile stays.
- **Pages instead of scrolling for the tiles** (user): four rows a page. Swipe,
  mouse wheel (one page a notch), Page Up and Down, or a click on the dots below
  the tiles; the page follows the finger and springs into place. One page: no
  dots. The panel keeps its height on every page, opens on page one, and the
  sliders, music and battery line stay below, always in view.
- While editing, holding a tile at the edge for half a second turns the page. A
  wide tile never splits over two pages. "More tiles" is a list and scrolls.
- Long lists (Wi-Fi networks, Bluetooth devices, sound outputs) still scroll.
- Tests: move, add, remove, resize, reset, restart keeps the order, a broken
  list falls back to the default without losing the other settings.

## In-use marks: camera, microphone, screen, location (user, 23 December 2026)

A separate piece of work, after the icons and notices above and after the boot
screen fix (user).

- **Mark:** a small pill at the left of the status icons, only while something
  is in use: camera and microphone green, screen sharing, recording and remote
  desktop red, location blue. Each has its own icon, so colour is never the only
  sign. It pops in with the icon, then shrinks to the icon alone after 3 s.
- It stays visible over full screen apps as a small dot in the corner, and it is
  never part of what is shared or recorded.
- **Click:** a list with the app's icon and name, what it uses, since when, and
  what it can do: "Stop sharing", "Mute for this app", "Close app". Below it
  "Used lately" for the last 24 hours, kept on this computer only.
- **Tiles** "Camera access" and "Microphone access" switch it off for all apps;
  an app that tries then gives one notice. "Location" likewise.
- **Shared screen or window** also gets a thin red frame on that screen.
- **Where the truth comes from:** PipeWire streams for microphone, camera and
  screen; our own portal and `nexus-comp` for sharing and screenshots; GeoClue
  for location; and opens of `/dev/video*` (inotify, then the user's own
  `/proc/*/fd`) for programs that take the camera directly. Events only, no
  polling. Our own level meters, face unlock and the volume page do not count
  as apps, but face unlock shows its own mark.
- Honest limit: a normal program outside a sandbox could read the microphone or
  camera without asking. The marks show it, and the off switch must hold for it
  too (device access is taken away, not only hidden). Settings says so.
- Permissions per app: Settings, Privacy: ask, allow, never, for camera,
  microphone, location and screen. Sandboxed apps are always asked first.
- Tests: fake camera, microphone, screencast and GeoClue source: mark appears
  within 0.5 s and goes away after; app name right; off switch really gives no
  picture and no sound; 0 frames when nothing changes.

## Prototypes

`prototypes/status/osd.html` is the confirmed motion of the notices (user: "Build
it", 23 December 2026); its spring values, sizes, places and times are the ones
to use. `battery.html` (charging as in A, the rest as in C) and
`wifi-ethernet.html` show the icons. They are only pictures: the real ones are Rust.

## The capsule of what is in use

A capsule left of the status icons while a program uses the screen, a camera, the
microphone or the location: a red live dot, then one coloured sign for each kind. A
microphone that is held open but muted is grey and struck through. The dot fades
three times when something starts and then rests, so that nothing is drawn while
nothing changes. A full screen window leaves only a small dot.

Pressing it opens "In use now": one group for each program, one line for each thing,
with one button that says what it really does ("Close app" where a program cannot be
told to stop). The capsule stays, with a ring; a second press closes the menu.
Neither is ever in a screenshot, a recording or a shared screen.

The watcher (`crates/nexus-portal/src/inuse`) must find PipeWire again after it was
restarted: systemd keeps its socket file, so waiting for a new file alone lost the
microphone and camera signs until the next sign-in.

## Headphones, earbuds and speakers

A connected sound device takes the place of the Bluetooth sign in the top bar: its
own sign (headphones, earbuds or speaker, from the device's class) with the battery
as a bar below. Red at 20 % and less, green with a bolt while charging. The bar is
left out when the device does not say its level; nothing is guessed. Of earbuds the
lower one counts; left, right and case are listed under Bluetooth.

With several devices the one that plays shows; the others are in quick settings.
Levels come from BlueZ, or from UPower for a USB headset with its own receiver.
One notice comes at 20 % and one at 10 %, and waits while the screen is shared.

Tested with pretend devices (`headphones.sh`, `headphones-low.sh`). Not tested yet
with real headphones, nor by a test: the level in the list of sound outputs.
