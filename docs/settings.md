# Settings

One native Rust app on `nexus-app`. The look and the order of pages are in
[settings-setup-look.md](settings-setup-look.md): categories with coloured icons
in the side bar under the person's picture and name, a Home page (this computer,
tiles for network, Bluetooth and battery, the pages opened most), then large rows
that open a page, with a path at the top to go back. Icons move once when a page
opens and stand still with "reduce motion". Below 700 px the side bar shows icons
only.

Rules:

- **Every control works or is not there.** Hardware the computer does not have is
  not shown. No fake data.
- Changes act at once and need no "Apply". Risky ones (resolution, turning off the
  last keyboard layout) go back by themselves after 15 s unless confirmed.
- The app has no rights of its own. Things of the system go through the service
  that owns them (NetworkManager, BlueZ, logind, timedated, localed, accounts-daemon,
  UDisks2, `nexus-appd`, our helper) and polkit's password window.
- Settings of the desktop are written with `nexus-config`, which keeps what it
  does not know. Quick settings and Settings use the same code (`nexus-system`),
  so they always agree.
- Search finds every row by name and by other words for it ("dark", "theme",
  "night mode"), also from the desktop search, which opens the page at the row.
  `nexus-settings --page display` for other programs.
- No wakeups while idle; lists (Wi-Fi, Bluetooth) scan only while their page is in
  view.

| Category | Pages |
|---|---|
| Home | This computer, tiles, used most |
| System | Display, Sound, Notifications, Power and battery, Windows and workspaces, Keyboard shortcuts, Boot menu, Remote desktop, About, Developer |
| Bluetooth and devices | Bluetooth, Touchpad and mouse, Keyboard, Printers and scanners, Casting |
| Network and internet | Wi-Fi, Ethernet and IP, Mobile hotspot, VPN, Proxy |
| Personalize | Colours, Background, Task bar and Start, Animations |
| Accounts | Your account (name, password), Sign-in options (PIN, fingerprint, face) |
| Time and language | Date and time, Language and formats |
| Accessibility | Seeing, Motion |
| Backup | Where to, when, folders, bring files back ([backup.md](backup.md)) |
| Privacy and security | Camera, microphone and location, Firewall and encryption, Lock screen, Recently used |
| Digital wellbeing | One page ([wellbeing.md](wellbeing.md)) |
| Update | One page ([upgrades.md](upgrades.md)) |

The ids and names are in `crates/nexus-config/src/pages.rs`; a page or row with
nothing behind it on this computer is not shown.

Apps are installed and removed in a program of their own, `nexus-apps`
([app-manager.md](app-manager.md)). Not built yet, so not shown: other users, a
magnifier and a screen reader.

## Arranging screens

System > Display shows every lit screen as a tile in the proportion of its
logical size, numbered by connector name, with its wallpaper. It is dragged
(mouse or finger) to any side of another at any height; near an edge or a middle
it is held softly and a guide line shows. Arrow keys move the chosen one by 10
pixels, with Shift by 1.

The placing is pure and tested (`apps/nexus-settings/src/arrange.rs`): screens
never overlap, share at least 32 pixels of edge so that the pointer can cross,
and none is left alone. The arrangement is shifted so that its top left is 0, 0.

A move is applied and kept at once; resolution, refresh rate, scale,
orientation, projection and HDR still ask "Keep these settings?". Layouts are
remembered for each set of monitors (`screens.json`) and the shell brings them
back.

- **Main screen** is listed first by the window manager, so the task bar is on
  it (when not on every screen). After sign-in, before anyone touches anything,
  the pointer and so the first windows begin there. The sign-in screen itself
  does not know it: it runs before anyone's settings are read.
- **Identify** asks the window manager to draw each number for 3 seconds.
- `Win+Shift+arrow` moves a window to the screen that lies that way.

Test: `tools/dev/smoke/arrange.sh` (2 and 3 virtual screens). Not tried on real
monitors, with mixed scales, or by touch.

## Developer

Settings > About > Developer (`pages/developer.rs`; also found by search). The
name, links to GitHub, the source and the website, and the contributors.

The list is asked of
`api.github.com/repos/Chandirasegaran/nexus-os/contributors` with `curl` only
when the page is opened: https only, 10 seconds, 256 KB, `User-Agent: NexusOS`
and nothing about the person or computer. It is kept in
`~/.cache/nexus/contributors.json` and not asked again within a day. Without an
answer the kept list, or just the developer, is shown with "Try again".

The answer is not trusted: bots and logins that are not letters, digits and
hyphens are left out, names are cut at 64 characters without control marks, at
most 100 rows, and every address is built here. Contributors are shown by their
login, since that list carries no full names.

Test: `tools/dev/smoke/developer.sh` (pretend server). Not tried against GitHub
itself.

## Keyboard shortcuts

Every shortcut of the window manager, in groups, found by words or by pressing
its keys. A row opens a menu: change, add other keys, switch off, back to the
usual keys. Keys another action has are only taken after asking (swap or
cancel). A shortcut of one's own starts an installed program (`app:<desktop id>`
in `[bindings]`). The `[bindings]` table of `settings.toml` is the only store and
holds only what differs from the defaults; the window manager reads it at once.
`Win + L` and `Ctrl + Alt + Delete` cannot be moved or switched off, also not by
editing the file; `Ctrl + Alt + F1`...`F12` cannot be taken.

The window manager would act on the pressed keys itself, so it lends the next
combination to Settings (`capture-keys` on its socket): only to the Settings
window that has the keyboard, for 10 seconds at most, ending at once when the
keyboard goes elsewhere, and never on a locked screen or beside a password
window. Locking and the secure menu work also during the wait.

Tests: each control changes the real setting and shows a change made elsewhere;
mocked services as in the quick settings tests; a refused password changes
nothing and says so; every row is found by search; keyboard only; pages dark and
light at 900 and 1400 px width; first picture under 0.4 s, under 100 MB, idle 0
frames.

## System > Boot menu

See [boot-menu.md](boot-menu.md). Shown on an installed system only. Tested
against a fake service (`tools/dev/smoke/boot-menu.sh`) and, for the real one,
in virtual machines (`tools/iso/boot_menu_test.py`).
