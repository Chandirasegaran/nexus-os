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
  UDisks2, PackageKit, our helper) and polkit's password window.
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
| System | Display, Sound, Notifications, Power and battery, Windows and workspaces, Keyboard shortcuts, About |
| Bluetooth and devices | Bluetooth, Touchpad and mouse, Keyboard, Printers and scanners |
| Network and internet | Wi-Fi, Ethernet and IP, Mobile hotspot, VPN, Proxy |
| Personalize | Colours, Background, Task bar and Start, Animations |
| Accounts | Your account (name, password), Sign-in options (PIN, fingerprint) |
| Time and language | Date and time, Language and formats |
| Accessibility | Seeing, Motion |
| Privacy and security | Camera, microphone and location, Firewall and encryption, Lock screen, Recently used |

The ids and names are in `crates/nexus-config/src/pages.rs`; a page or row with
nothing behind it on this computer is not shown.

Not built yet, so not shown: Apps and Update (with the app manager, the program
`nexus-apps`) and their tile, other users, going back an update, on-screen
keyboard in Accessibility, face sign-in, "ask for the password after", changing
the account picture, shortcuts for a magnifier and for connecting a device.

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
