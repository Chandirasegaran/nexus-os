# Settings

One native Rust app on `nexus-app`, look as in `prototypes/desktop` ("Settings"):
side bar with icons, one line at the top with title and search, groups of rows.
Easy to find things as in Windows settings.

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

| Page | Holds |
|---|---|
| Network | Wi-Fi: list, connect, password, hidden, forget, share by QR, private address, metered; Ethernet; IP and DNS by hand; hotspot with name, password, band, limits; VPN: WireGuard and OpenVPN import; proxy; aeroplane mode |
| Bluetooth and devices | Pair, battery, sound profile, rename, forget; printers (CUPS, driverless first); mouse; touchpad with gestures; keyboard; pen when there |
| Display | Screens to drag into place, resolution, rate, scale 100 to 300 % in steps of 25, turn, main one, mirror; night light with times; brightness of each; HDR and variable rate when they really work |
| Sound | Output, input with level meter, volume per app, balance, test sound, system sounds per event with preview, start-up sound |
| Notifications | On per app, do not disturb with times, on the lock screen, how long |
| Power and battery | Mode, screen off, sleep, lid, power button, 80 % limit, battery health, saver, percentage shown |
| Personalize | Light, dark, by time; accent; wallpaper (own pictures, per screen, fit); lock screen; boot colours; task bar and Start; top bar; corners; motion |
| Windows and workspaces | Snap, gaps, joined windows, workspaces, hot corners, gestures, Alt+Tab |
| Apps | Installed apps with size, uninstall, start with the computer, default programs, permissions |
| Accounts | Picture, name, password, sign-in options (PIN, finger, face), other users, automatic sign-in |
| Time and language | Zone, automatic time, clock form, first day; language; Tamil and other keyboards; formats |
| Privacy and security | Camera, microphone, location, screen per app; used lately; firewall; lock time; disk encryption state; Secure Boot state |
| Accessibility | Text size, pointer size, contrast, less motion, sticky and slow keys, zoom, screen reader |
| Update | Security updates by themselves, what is new, history, go back |
| About | Name of the computer, version, hardware, licences, copy for support |

Order: (1) frame, search, Personalize, Windows, Display, Sound, Notifications;
(2) Network, Bluetooth, Power; (3) Time and language, Accessibility, Privacy,
About, printers, input devices; (4) Accounts (after login work), Apps and Update
(with the app manager).

Tests: each control changes the real setting and shows a change made elsewhere;
mocked services as in the quick settings tests; a refused password changes
nothing and says so; every row is found by search; keyboard only; pages dark and
light at 900 and 1400 px width; first picture under 0.4 s, under 90 MB, idle 0
frames.
