# App tray

The small icons of programs that keep running without a window: Telegram, Claude,
Slack, Discord, Steam, Nextcloud, VLC. Missed in the first plan; without it a
person cannot reach or quit such a program.

## What a person sees

- **Place:** in the top bar at the right, left of the status icons and of the in-use
  capsule, 18 px, the same distance as its neighbours. One-colour icons take the
  bar's text colour, coloured ones stay as they are.
- **Many:** the first 5 show; the rest are behind a small arrow, in a panel with names.
  Dragging changes the order and moves icons in and out. Remembered by program.
  No icon, no arrow and no gap.
- **Left click** opens the program's window, **right click** its own menu in our look
  (sections, ticks, choices, submenus, greyed entries, icons, shortcuts).
  Middle click and the wheel are passed on. The name shows on hover. A program that only has
  a menu shows it on left click too.
- **Attention:** its attention icon, or a dot of the accent colour. No blinking.
- **Keyboard:** Win+B goes to the tray, arrows, Enter, Menu key. Read out by name.
- **Settings > Task bar and Start:** which icons always show, and the tray off.

## How

- `org.kde.StatusNotifierWatcher` and a host in the desktop session, before any
  program of the person is started: many look once, at their start, and then never again.
  When the shell is started again, the programs come back by themselves.
- Menus by `com.canonical.dbusmenu`. Both spellings of registering (a bus name, or a
  path with the caller's name), Ayatana's and KDE's variants, and items without a menu.
- Icons by name (their own theme folder too) or as pixels, the best size for the scale;
  changes are taken at most 10 times a second and cost nothing while still.
- **Not to be trusted:** sizes, texts and depths are limited, a slow or dead program never
  holds up the bar (2 s, asynchronous), nothing is loaded from the network, and only the
  icon types we know are read. A program that leaves the bus loses its icon.
- Clicks carry an activation token, so that the window really comes to the front.
- Very old programs know only the X11 tray (XEmbed), such as Pidgin 2, HexChat and
  programs in Wine. They get no icon; their windows work.
- The list is `nexus-tray-watcher`, a small process the session starts before the
  person's programs (they wait 2 s at most) and starts again should it stop. The host and
  the menus are in `crates/nexus-tray`, the drawing in the shell's `tray.rs`.
- Without a top bar the icons are in the task bar, beside the clock.
- Turned off in Settings, apps that are open may keep to their icon until they are
  started again: many ask only once.

## The task bar when it is full

With many programs open the icons never overlap or slide under the join
button. In this order: the search box becomes a round button and names
beside the icons go away, the weather goes, and what still does not fit
goes behind a "More" arrow at the end of the icons. It opens a list with
icon, name and the open mark; click, right click, middle click and the
keyboard do there what they do in the bar. The program in front is always
in the bar, and a window behind the arrow minimises into the arrow. With
room for all, the bar looks as before. The layout is unit-tested for 0 to
60 programs at laptop widths, each bar size and side, with and without
names, clock and tray; `tools/dev/smoke/taskbar-full.sh` opens the list on
the real desktop. The list has no unread marks, previews or dragging.

## Tested

`tools/dev/smoke/tray.sh`: pretend programs of every kind, at 100, 125 and 200 %, light and
dark. `tray-real.sh`: VLC and an Ayatana sample from Debian. **Not proven:** Electron
apps (Claude, Slack, Discord), Telegram, Steam and Nextcloud, real wheels and touch.
