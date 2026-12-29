# NexusOS desktop build plan

Written 23 December 2026. The look and behaviour to build are in [prototypes/desktop](../prototypes/desktop/README.md).

## Goal

A Debian-based system that boots with one continuous animation into our own desktop, written in Rust, with smooth motion throughout and low resource use.

"From scratch" here means our own window manager, shell, apps, motion system and boot animation. The Linux kernel, graphics drivers, NetworkManager, PipeWire and systemd come from Debian. Rewriting those would take years and make the system less secure.

This is the plan and the reasons behind it. What is built is in [TODO.md](../TODO.md); how each part works is in its own document ([list](README.md)).

## Where the code stood on 23 December

Before any of this was built. Kept because it explains the decisions; none of these gaps is open today.

| Part | Then | Consequence |
|---|---|---|
| Window manager | Uses labwc, an existing C compositor | We cannot build our own window animations, overview or gestures on it |
| `nexus-taskbar`, `nexus-greeter`, `nexus-session` | Print one line and exit | Choosing "NexusOS" at a login screen would end the session at once |
| Desktop on screen | One GTK program that draws pretend windows inside itself | Other apps such as a browser cannot appear in it as real windows |
| `nexus-terminal` | Text buffer only | Cannot run a shell |
| `nexus-installer` | Plans partitions, does not install | The system cannot be installed |
| Release ISO | Logs in automatically; password `nexus`; admin rights without a password | Fine for a live demo, unsafe if installed |
| Boot animation | Theme exists, but the release ISO does not install Plymouth | It never plays |
| Kernel manifest | Names packages that Debian does not have, and calls 7.3 "LTS" | kernel.org does not list 7.3 as long-term |
| Face unlock | Settings use `pam_howdy` | Howdy is not in Debian 13, so it cannot work. Replaced by `nexus-face` |

Worth keeping as libraries: file operations, app search, notifications, `/proc` reading, calculator, driver matching, partition safety checks, the greetd message format and crash-restart logic.

## Main decisions

| Choice | Decision | Why |
|---|---|---|
| Base | Debian 13 now; Debian 14 after its release | 13 is the current stable. The first freeze for 14 starts on 15 March 2027, and it has no release date |
| Kernel | 7.3 from Debian backports, with matching firmware | Newer hardware support. Built, signed and patched by Debian, so we never build a kernel. Backports moves on to newer versions, so each update is tested in QEMU before our users get it |
| Window manager | New `nexus-comp`, built on Smithay 0.7 | Rust library also used by niri and COSMIC. It handles drivers and protocols; we write all behaviour and motion |
| Interface | iced 0.14 with `iced_layershell`, wrapped in our own `nexus-ui` | Rust, supports panels, can draw without the GPU. The wrapper keeps it replaceable |
| Login | greetd with our `nexus-greeter` | Small, already in Debian, and our message code exists |
| Boot and shutdown picture | `nexus-splash`, our own Rust program, instead of Plymouth | Draws in step with the screen, follows the theme, handles disk passwords, and shows real shutdown steps |
| Old apps | Xwayland, started only when needed | No memory cost until an X11 app opens |
| Drivers | All of Debian's redistributable firmware and drivers in the ISO | Wi-Fi, Bluetooth, sound and graphics work at first start. NVIDIA's own driver is offered at install, since it depends on the card |
| Installer | Our own `nexus-installer` in Rust | One simple flow with dual boot |
| Hardware clock | Local time, always | Matches Windows when dual booting |
| Memory runs out | NexusOS closes nothing by itself: zram, a warning from the shell, and the program that fills the memory is paused (docs/low-memory.md) | Closing loses unsaved work, so the person decides. The kernel's own killer stays as the last resort and takes apps first |
| Packaging | `.deb` packages from our own signed repository | Updates arrive through normal `apt` |

Fluent colours, the cyan accent and GTK go. The prototype's green and yellow tokens replace them in `shell-core`.

## Native only

Every part of NexusOS that we make is a native Rust program that draws its own window: shell, Settings, Files, store, installer, login, all apps. **No web view, no Electron, no HTML or JavaScript for a user interface**, not even for one page. This is a rule, not a preference.

- `tools/dev/check-native.sh` fails when a web engine gets into our crates or into the ISO's packages. It runs before every release and with every full test run.
- Sign-in pages of others, such as a hotel Wi-Fi page or a Google account, open in the user's browser.
- HTML in `prototypes/` is only a drawing to agree on the look. None of it ships.
- Browsers and apps that people install themselves are their choice.

| Budget, checked in tests | Limit |
|---|---|
| Whole shell: bars, Start, search, notifications, quick settings | 60 MB, and 0 pictures drawn when nothing changes |
| A simple app, such as Calculator or Notes | opens within 200 ms, under 40 MB |
| Settings and Files | opens within 300 ms, under 80 MB |
| Any panel, such as Start or quick settings | first picture within 50 ms of the click |
| Animations | follow the screen's rate; at most 1 in 100 pictures late |

A feature that breaks its budget is not done.

## App icons and Firefox

- Our app icons come as two sets, `assets/icons/apps` for light mode and `assets/icons/apps-dark` for dark mode. They switch together with the theme, without a restart.
- Programs of others keep their own original icon. Firefox always shows Mozilla's logo.
- Firefox is the newest normal version, from Mozilla's own signed apt repository, and is updated from there. The pin lets only Firefox and its language packs in from that repository.

## Structure

```text
nexus-splash ─> greetd ─> nexus-greeter ─> nexus-session
                                          ├─ nexus-comp    windows, workspaces, gestures, all window motion
                                          ├─ nexus-shell   top bar, task bar, Start, search, quick settings, notifications
                                          └─ nexus-*       apps, each its own process
```

- `nexus-comp` never waits for the shell. If `nexus-shell` crashes, windows stay open and the shell restarts.
- The shell is one process, not one per panel, to save memory.
- New library crates: `nexus-motion` (animation), `nexus-ui` (controls and theme), `nexus-ipc` (private socket between shell and window manager).
- Smithay lists open windows to other programs but has no screen-capture support in 0.7.1. We need our own window control messages for the task bar, and must write the capture protocol for screenshots and screen sharing.

## Motion

Every animation comes from `nexus-motion`, so it all feels related. It uses springs, which can be interrupted: if you reverse a swipe halfway, the window follows from where it is.

| Moment | Motion | Target length |
|---|---|---|
| Hover, press, switches | Colour and small movement | 120 ms |
| Start, menus, quick settings | Rise 8 px and fade in | 160 ms |
| Search | Scale from 98% and fade in | 160 ms |
| Window open and close | Scale from 96% and fade; closing is faster | 200 / 140 ms |
| Minimize and restore | Window travels to its task bar icon | 240 ms |
| Maximize and snap | Edges move to the new position | 240 ms |
| Workspace switch, overview | Follows the fingers, then settles with a spring | up to 300 ms |
| Lock and unlock | Clock lifts away as the desktop appears | 300 ms |

### Boot, as one shot

1. **Start:** deep green screen (`#153A30`) with a small yellow point.
2. **Loading:** a ring fills clockwise beside the point until it is the Power ring, our logo. Real boot progress fills it, so nothing loops while waiting.
3. **Login:** the mark moves up and the clock and user appear below it.
4. **Desktop:** the mark shrinks into the Start button, the task bar rises, and the wallpaper opens behind it.

`nexus-splash` keeps its last picture on screen while our compositor starts, and the compositor's first frame is the same picture. This avoids a black flash where the graphics driver allows it.

The animation must never lengthen boot. If startup finishes early, it jumps to the end.

### Keeping motion light

- Draw only the part of the screen that changed, and draw nothing when nothing moves.
- Animate position, scale and opacity on the GPU. Apps are not redrawn during window motion.
- Draw shadows once and reuse them. No live blur by default.
- Hand full-screen video and games straight to the display when the hardware can.
- If frames are missed repeatedly, switch to simple fades. "Reduce motion" does the same on request.

In our apps the motions live in `nexus-app` and `nexus-ui`, so no app has its
own: pages and tabs (170 ms), dialogs and sheets (180 ms), menus and toasts
(160 ms) rise 8 pixels into place under a clearing veil. An app says what is on
screen with `App::page` (the title line's tabs by default) and may name the part
that moves with `Cx::arrive`. Input is never held back, no frame is drawn at
rest, and with "reduce motion" nothing moves. A menu opened by key appears at the
control that has the keyboard (`nexus_ui::marks`).

## Keyboard shortcuts

Windows shortcuts work the same way here. The window manager owns them, so they work in every app, and Settings can change them. On the lock screen only volume, brightness and accessibility keys work.

| Keys | Action | Phase |
|---|---|---|
| Win | Start | 2 |
| Win+S, Win+Q | Search above the task bar | 2 |
| Alt+Space | Search in the middle of the screen | 2 |
| Win+arrows | Snap, maximize, restore, minimize | 1 |
| Win+Shift+left or right | Move window to the next monitor | 1 |
| Win+Z | Snap layouts | 2 |
| Win+D, Win+M, Win+Shift+M | Show desktop, minimize all, restore all | 1 |
| Alt+Tab, Alt+Shift+Tab | Switch windows | 1 |
| Alt+F4 | Close window | 1 |
| Win+Tab | Overview | 1 |
| Ctrl, Ctrl | Show where the pointer is; can be switched off | 2 |
| Win+Ctrl+D, Win+Ctrl+F4, Win+Ctrl+left or right | New, close, switch workspace | 1 |
| Win+1 to Win+9 | Open or switch to a task bar app | 2 |
| Win+T, Win+B | Focus the task bar, focus the status icons | 2 |
| Win+A, Win+N | Quick settings, notifications | 2 |
| Win+W | Weather and widgets | 2 |
| Win+V | Clipboard history | 2 |
| Win+. | Emoji and symbols | 2 |
| Win+R | Run a command | 2 |
| Win+X | Power menu | 2 |
| Win+J, Win+Alt+arrow | Join or separate the windows of this workspace; move the gap ([joined windows](joined-windows.md)) | 2 |
| Win+P, P again steps, letting go applies | Screens: this one only, duplicate, extend, second only | 2 |
| Win+K | Cast to a TV or speaker, or connect a Bluetooth device | 4 |
| Win+L | Lock | 3 |
| Ctrl+Alt+Delete | Lock, sign out, task manager | 3 |
| Ctrl+Shift+Esc | Task manager | 4 |
| Win+E, Win+I | Files, Settings | 4 |
| Win+Shift+S, Print Screen | Snip | 4 |
| Win+Print Screen | Save the full screen to Pictures | 4 |
| Win+Shift+R | Record the screen | 4 |
| Win+plus, Win+minus, Win+Esc | Magnifier | 6 |
| Win+Space | Switch keyboard language | 1 |

### Built-in tools behind them

- **Clipboard history:** text and pictures, pin, search, delete, clear all. Kept in memory only, except pinned items. Entries that password managers mark as secret are never kept.
- **Emoji panel:** search, recent, skin tones, symbols. Types into the app you were using.
- **Snip:** part, freehand shape, window or full screen, with an optional delay. Copies at once, then offers marking up, blurring and saving.
- **Screen recorder:** part, window or full screen, with optional system sound, microphone and pointer. Uses the graphics chip to encode when it can. A red mark stays in the top bar while recording.

## Quick settings and status icons

Quick settings (Win+A, or a click on the status icons) handles daily jobs without opening Settings. Everything is in this one panel, and each item opens in place, with a back arrow.

- **Music:** what plays now, with cover, title and artist. Play, pause, next, previous, a bar to jump in the song, shuffle and repeat. Works with every player that supports it, such as our Music app, Spotify, VLC and videos in a browser (MPRIS). With several players, swipe or click to pick one. A button beside the song moves it to another speaker, earphone or TV.
- **Sound:** choose output and input, volume for each app, and switch by itself when headphones connect. The choice is remembered for each device.
- **Screens:** the same four choices as Win+P, with a small picture of the layout. A change goes back after 15 seconds unless confirmed. Layouts are remembered for each set of monitors.
- **Network:** choose a Wi-Fi network and type its password there, Ethernet, hidden networks, phone tethering, VPN, and Network boost.
- **Hotspot:** share the internet with other devices, also while Wi-Fi itself is connected. Many Wi-Fi chips can do both at once: we add a second, virtual Wi-Fi card for the hotspot and put it on the same channel as the connected network, because most chips have one radio. If the network moves to another channel, the hotspot follows and devices reconnect.
  - Choose what to share: Wi-Fi, Ethernet, phone tethering or VPN.
  - Name, password (WPA3 or WPA2), a QR code to join, the list of joined devices with data used, a block button, a data limit, and automatic off when nobody is joined.
  - The panel asks the chip what it can do. If it cannot do both at once, it says so and offers to share Ethernet or tethering, or to use a USB Wi-Fi stick as the second card.
  - Joined devices reach the internet but not this computer's files or services, unless allowed. Shared speed is about half when one radio does both jobs, and the panel says that.
- **Bluetooth devices:** turn on and off, pair, connect and disconnect, with picture, name and battery level. Earphones show left, right and case when the device reports them. Otherwise one level, or none; we never guess a number.
- **Buttons and sliders:** brightness of each screen, volume, night light, dark mode, Do not disturb, airplane mode, power mode, cast, screen recording, and keyboard layout. People choose which are shown and in what order.

Battery levels come from BlueZ and UPower. Left, right and case levels use maker-specific messages, so they need work for each brand. AirPods and Google Fast Pair devices come first.

A small card appears when known earphones connect, with their picture and battery, then moves into the status icon.

**Animated icons.** Each plays once when the state changes, then stays still, so an idle screen draws nothing. The only repeating one is "connecting", which stops after 30 seconds.

| Icon | Connecting | Connected | Lost |
|---|---|---|---|
| Ethernet | Dots travel along the cable | Plug clicks in, short yellow glow | Plug slides out |
| Wi-Fi | Arcs fill one by one | Arcs settle at signal strength | Arcs fade, small cross |
| Bluetooth | Two waves move outwards | Mark joins the device's picture | Mark dims |
| Battery | | Bolt drops in when charging starts | Colour change at 20% and 10% |
| Network boost | Lines run towards one point | Lines join in one point | Line drops off, the rest stay |

"Connected" means the internet was reached, not just the router. Without internet the icon shows a small warning.

Chosen look of the battery, Wi-Fi and Ethernet icons, and the on-screen notices
(volume, brightness, mute, Caps Lock, Num Lock, aeroplane mode, charger):
[status-icons.md](status-icons.md).

## Screens, laptops and desktops

One system for both. It looks at the hardware at start and shows only what fits: no battery icon on a desktop, no trackpad page without a trackpad.

### Screens and HDR

| Feature | Plan | Phase |
|---|---|---|
| High refresh rate | Each monitor runs at its own best rate, such as 60 Hz beside 165 Hz | 1 |
| Scaling | Sharp at 100% to 300% in 25% steps, different on each monitor | 1 |
| Night light | Warmer colours on a schedule or at sunset | 2 |
| Variable refresh rate | For full-screen games and video, on by choice | 4 |
| 10-bit colour and monitor profiles | Correct colours from ICC profiles or the monitor's own data | 6 |
| HDR | HDR10 video and games in full screen first, then in windows beside normal apps | 6 |

HDR needs three parts that Smithay 0.7.1 does not have: the Wayland colour management protocol, drawing with a wider colour range, and sending HDR details to the monitor. We write them ourselves.

- HDR turns on only when the monitor and graphics chip both support it. One switch for each monitor, off at first.
- Normal apps keep their usual look, with a slider for their brightness while HDR is on.
- Screenshots of HDR content are converted so they look right elsewhere.
- Support depends on the driver. AMD and Intel come first, then NVIDIA.
- Virtual machines have no HDR, so a real HDR monitor must confirm it.

### Laptops

- **Battery:** time left, health, charge limit where the maker's driver allows it (such as stop at 80%), and warnings at 20% and 10%. It saves work and sleeps before the battery is empty.
- **Power modes:** Saver, Balanced and Performance, switching with the charger. Saver lowers the refresh rate, shortens animations and pauses background work.
- **Lid and sleep:** closing the lid sleeps, unless an external monitor is connected. The screen locks before sleep, never after.
- **Hibernate:** offered when there is enough swap and Secure Boot allows it.
- **Trackpad:** tap, two-finger scrolling, natural scrolling, palm rejection, gestures and speed.
- **Keys:** brightness, keyboard light, microphone mute, airplane mode and Fn keys.
- **Two graphics chips:** the desktop uses the efficient one. Right-click an app to run it on the powerful one.
- **Docking:** connecting a dock restores its monitor layout. Windows return to where they were.
- **Touch and 2-in-1:** touch, pen, screen rotation and an on-screen keyboard. Phase 6.

### Desktops

- Several monitors, each with its own wallpaper, scale, workspaces and task bar choice.
- A workspace without a window goes away once it is left; one always stays.
- Full power by default, with no sleep while something plays or downloads.
- Monitor brightness from Quick settings, over the cable (DDC/CI), when the monitor supports it.
- Mouse speed and acceleration, extra mouse buttons, game controllers, and wake from keyboard or network.
- Works without Wi-Fi, Bluetooth or a camera.

Laptop battery, power modes, lid and keys belong to phase 2. Two graphics chips and docking belong to phase 4. **Check before release:** at least one Intel laptop, one AMD laptop, one laptop with two graphics chips and one desktop with two monitors. Laptop battery life is compared with Debian GNOME on the same machine.

## Disk warnings

A dying disk and a full disk are told in time (docs/disk-warnings.md).

- **Never delete for the person.** A full disk is warned about early; we open a place where they look and decide. No file, Trash or Downloads is emptied by itself or by one click; what removes something shows it and asks first.
- **Health from UDisks2,** which already reads it: no smartmontools and no new root code. Only the disk's own verdict is a warning, never an odd raw value or the temperature.
- **No resident program:** a user timer runs `nexus-disks`, which ends when there is nothing to say.

## Casting

Win+K, or Cast in quick settings, lists every screen and speaker nearby. One click starts, and the same place stops it.

**From this computer:**

| Device | How | What it can show |
|---|---|---|
| Miracast TVs, sticks and projectors | Wi-Fi Direct, set up through NetworkManager, or the normal network when the TV supports it. H.264 picture and AAC or LPCM sound | Whole screen, or as an extra screen |
| Chromecast and Google TV | Found on the network, controlled with the Cast protocol | Whole screen, one window, or a video, song or photo sent as a file |
| Cast speakers and speaker groups | Same | All sound, or one app's sound |
| DLNA TVs | UPnP | Videos, songs and photos |
| AirPlay speakers | PipeWire's own support | All sound, or one app's sound |

- **Choices:** the whole screen, one window, or a new empty screen that works like a second monitor. Smooth video or fast response. With or without sound.
- **Files:** right-click a video, song or photo and choose Cast. The file is sent as it is when the TV can play it, so quality stays full and the processor rests. Media keys and the notification control it.
- **Low load:** the graphics chip encodes through VA-API or NVENC. Without one, software encodes at 720p and says so. Quality follows the Wi-Fi speed.
- **On screen:** a coloured sign in the top bar shows that the screen is being shared. Notifications stay off the TV unless allowed.

**To this computer:** the PC can act as a wireless screen for a phone or another PC through Miracast. It is off until turned on, and each device needs a yes or a PIN.

**Safety:** nothing listens and no firewall port is open until casting starts. Ports open only for the chosen device, on that network, and close at the end. On networks marked public, casting asks first.

**Limits we tell people about:**
- Miracast needs a Wi-Fi chip and driver with Wi-Fi Direct. If it is missing, the list says so. On many chips Miracast and the internet share one radio, so Wi-Fi can slow down.
- Copy-protected video (HDCP), such as Netflix, does not show on Miracast. Such apps have their own Cast button, which works in browsers that support it. Firefox does not.
- Chromecast delay depends on the method. Google's low-delay mirroring uses the open source Open Screen library. If the TV refuses it, we use a normal stream with a delay of some seconds, fine for films but not for games.

**How:** `nexus-castd`, in Rust, starts on demand. It takes the picture from the window manager through PipeWire and encodes with GStreamer. Copyleft programs such as GNOME Network Displays serve only as a reference for behaviour, and no code is copied.

**Checks:** a pretend Miracast and a pretend Chromecast receiver run in tests on virtual Wi-Fi (`mac80211_hwsim`) and a virtual network. Targets on real devices: under 200 ms delay for Miracast and for low-delay mirroring, sound and picture within 40 ms of each other, and one hour with no break. Real TVs are on the list for real-computer tests.

## Remote desktop (RDP)

User, 23 December 2026. Works both ways, native Rust, built on the IronRDP
crates (check licence, server state and hardware video before starting; FreeRDP
is the fallback).

**Connect to another computer** (Windows, NexusOS, any RDP server)

- App "Remote desktop": saved computers with a picture, search on the network,
  recent ones in Start and search; opens `.rdp` files.
- Full screen or window that resizes the other side, several monitors, sharp
  text at any scale, sound both ways, clipboard with text, pictures and files,
  shared folders, printers later. Win keys go to the other side in full screen.
- Passwords live in the keyring. A changed certificate stops and asks.

**Let others connect to this computer** (Settings, Remote desktop)

- **Off by default.** Turning it on asks for the password and shows the name and
  address to use. Works with the Remote Desktop programs of Windows, Android,
  iPhone and Mac.
- Network Level Authentication over TLS only, no old RDP security. Its own
  password, separate from the PIN; users are chosen one by one; wrong passwords
  slow down and then lock out. The firewall opens for private networks only,
  never public ones, and closes again when it is switched off. The page advises
  a VPN for use over the internet.
- Screen picture and input go through `nexus-comp` with its own permission, not
  through the general screenshot path. While someone is connected, a mark shows
  in the top bar with "Disconnect"; the local screen can be locked meanwhile.
- First version: share the session that is signed in, also while it is locked.
  Later: sign in remotely when nobody is signed in.
- Drawing nothing costs nothing: only changed parts are sent, video by the GPU's
  encoder where there is one.

**Tests:** FreeRDP client against our server and our client against xrdp or a
second NexusOS in QEMU: sign-in, wrong password, lock-out, certificate change,
clipboard, resize, two monitors, port closed when off.

## Network boost

Uses several internet connections at the same time: Ethernet, Wi-Fi, USB or Bluetooth phone tethering, and mobile data. The idea comes from [Plexo](https://github.com/anmolkapil/plexo) (MIT licence), which joins connections for its own downloads. Ours covers the whole system, with our own Rust code.

**No kernel change is needed.** Debian's kernel already includes routing by policy, multipath routes and eBPF. A changed kernel would lose Debian's signature and quick security fixes, and would not add speed.

It is part of the system's networking, not an app. `nexus-netd` works beside NetworkManager: NetworkManager connects each network, and `nexus-netd` joins them. Chrome, Firefox, games, updates and every other program use it without any set-up. There is one switch in Quick settings, and no relay server or account.

| Part | What gets faster | How |
|---|---|---|
| Share, for every program | Browsing, streaming while downloading, updates, torrents, several things at once | Each new connection goes to the network with the most free speed, using nftables marks and a routing table for each network. A web page opens many connections, so they spread out |
| Split downloads, for browsers and our apps | One large file, close to the sum of the networks | A small add-on, built into the browsers we ship and offered for Chrome, hands large downloads to the system's `nexus-get` service. It fetches parts over every network and shows progress in the browser and the task bar. It works when the server allows partial downloads; otherwise the file downloads normally |

**The limit.** One connection, such as a single video call or game, stays on one network. The server at the other end sees each network as a different address, and would need to help join them. The system cannot split a browser's download by itself either, because the traffic is encrypted; that is why the browser needs the add-on.

**Rules that keep it reliable**

- One website stays on one network for a while, because banks and logins may refuse an address that changes.
- Calls and games stay on the network with the lowest delay.
- Local devices, VPN traffic and Wi-Fi sign-in pages are never spread. When a VPN is on, Boost turns off unless the user says otherwise.
- If a network fails, new connections move at once. Existing ones on it break, and programs reconnect.
- Each network keeps its own DNS. Firewall rules apply to all of them.
- Phone data is not used until the user allows it, with a monthly limit and a counter.
- Two networks behind the same router give no gain. We detect this by comparing public addresses and say so.
- Quick settings shows the live speed of each network and one switch.

**In 0.1.2** only Share is built, as routing rules in the system helper instead of `nexus-netd` and nftables marks: [network-boost.md](network-boost.md) says what differs.

**Checks:** in a virtual test network with two limited links (50 and 30 Mbit/s), a split download reaches at least 85% of the sum. With Share on, 20 parallel downloads reach at least 80%. Pulling one link never stops new connections. Turning Boost off restores the exact earlier routes.

Quick settings, icons and battery levels belong to phase 2. Network boost belongs to phase 4.

## Apps: install, update, remove

One place for every app, whatever file it came from: **Settings, Apps**. It works like Windows: a searchable list with icon, name, version, size, install date and source, and buttons to open, update or uninstall. Right-clicking an app in Start or the task bar also offers Uninstall.

### Installing

Double-click a file in Files, or drop it on Settings. One window shows the app's name, icon, version, size, source and what it needs, with one Install button.

| File | How it is installed | Updates |
|---|---|---|
| `.deb` | Through `apt`, so needed packages come along. Shows what will be added or removed first | From its repository if it has one. If a newer `.deb` is opened, the button says Upgrade |
| AppImage | Copied to the user's apps folder, made runnable, and added to Start with its icon. No administrator password | From the update address inside the file, when it has one |
| `.tar.gz`, `.tar.xz`, `.zip` with a ready program | Unpacked to the user's apps folder. We find the program, icon and name, and ask when unsure | Opening a newer archive replaces the old version and keeps settings |
| Archive with source code | Not installed. We say it is source code and open it as a folder | |
| `.rpm`, `.exe`, `.msi` | Not supported. We explain why, and look for the same app in the store | |
| Store apps | Debian's packages, with search, pictures and categories | With system updates |

### Updating

- The Updates page lists apps and system updates together, with sizes and what changed. Update one, or all.
- `.deb` files without a repository, such as some downloaded apps, are marked "Does not update by itself".
- Nothing installs by itself until the person switches it on. Then security, Firefox and NexusOS fixes do, outside the hours of use, each with an undo ([upgrades.md](upgrades.md#what-installs-by-itself)). Waiting security fixes are told either way.
- Never restarts by itself. It says when a restart is needed.

### Uninstalling

- Uninstall shows what goes and how much space comes back. Settings and data of the app stay unless "Also delete its data" is ticked, and we list those folders first.
- Parts of the system, such as the desktop, kernel and login, cannot be removed here. If removing an app would take system parts with it, we stop and say so.
- Leftover packages that nothing needs are offered for clean-up, never removed silently.
- Uninstalled AppImage and archive apps go to Trash, so a mistake can be undone.

### Safety

- `nexus-appd` is a small system service that does the administrator work. The window itself never runs as administrator. Each request is checked and needs the user's password or fingerprint.
- A downloaded `.deb` gets full control while installing, so the window says so, and shows whether its source is known.
- AppImage and archive apps never get administrator rights. Archives are checked for paths that try to escape the folder.
- Only one install runs at a time. After a power cut, the next start repairs unfinished installs.

`nexus-apps` already has the package list reader and safe uninstall rules, so we build on it. This belongs to phase 4, right after Settings and Files.

**Checks:** install, upgrade and remove one of each kind in a virtual machine and find no leftovers beyond the ones we list. Try a broken `.deb`, a harmful archive, a full disk, and a power cut during install. Try to remove the desktop and be refused.

## Backup

- **restic** from Debian does the copying: it keeps versions, copies only what
  changed, can encrypt, and its backups can be read without NexusOS.
- It runs **as the person**, started by their own systemd timer and when a disk
  appears. No new root code, no program that stays running.
- **All older versions are kept** unless the person chooses a shorter time, and
  a full disk is never emptied by itself: NexusOS does not delete a person's
  files (owner's rule).
- **No network folders** until restic is proved safe on such a mount.

How it works: [backup.md](backup.md).

## Fonts, languages and developer tools

**In the ISO**

- **Developer tools:** `build-essential`, cmake, gdb, git, Python with pip and venv, `rustup`, and kernel headers with DKMS so extra drivers can build.
- **Tamil:** Anek Tamil as the system font, chosen because it matches Hanken Grotesk and has every weight. Noto Sans and Serif Tamil and Lohit are also there, Tamil99 and InScript keyboards, typing Tamil by sound, and Tamil Firefox. The installer and Settings can choose Tamil. Our own apps get a Tamil translation in phase 6.
- **Office fonts:** Liberation, Carlito and Caladea. They have the same letter widths as Arial, Times New Roman, Courier New, Calibri and Cambria, so documents keep their layout.

**Microsoft fonts** cannot be built into the ISO, because their licence does not allow us to ship them inside another product. Two easy ways instead:

- The installer and Settings, Fonts have one button, "Get Microsoft fonts". It shows Microsoft's licence, then downloads Arial, Times New Roman, Verdana, Georgia and the others that Microsoft released for the web.
- On a dual-boot PC, Settings offers to use the fonts from the user's own Windows, including Calibri and Segoe UI. They are read from there, not copied into our files. The user confirms that their Windows licence allows it.

## Boot and shutdown screens

Plymouth draws on its own clock, so its pictures can never match the screen. `nexus-splash` replaces it. The Plymouth theme stays in the repository until the new program has passed every test.

**Smooth.** The kernel tells the program when the screen has shown a picture (page flip), and only then the next one is drawn. So it runs at the screen's own rate: 60, 120, 144 or 240 Hz. The ring is drawn as a curve at any angle, not from ready-made pictures, and moves by time, not by frame count. Only the square around the ring is redrawn.

**Honest progress that never jumps.** The ring follows real boot steps. The times of the last boot are kept, so between two steps the ring moves on slowly towards the next one, but never passes it. At the end it speeds up softly and closes. A first boot uses built-in times.

**Theme colours.** The dot, the ring and the background follow the chosen accent and theme. Each accent has its own deep background, such as navy for Sky and plum for Rose. Pollen, the normal one, keeps our green. People can change it in Settings, Personalization, Boot and shutdown screen, with a live preview: the background follows the accent (normal), black, always green, or any own colour, and an own accent. A free accent gets a deep background of the same colour, worked out by itself. Text turns dark on a light background, so it can always be read. Black suits OLED screens. A disk cannot be read this early, above all an encrypted one, so the colours travel in a tiny extra start-up file, `/boot/nexus-splash.img`, that GRUB loads before the normal one. Changing the theme rewrites only this file of about 1 KB, by a small system service that accepts nothing but colours. A missing or broken file means the normal colours. The compositor's hand-over uses the same colours.

**Shutdown, restart and sign out, with live text.** Like the messages of the Windows XP days, but true:

1. **In the desktop:** the screen dims to the splash colour and the ring appears, full. Apps are asked to close one by one: "Closing Firefox". A line goes when its window is really gone. An app with unsaved work can show its question: "Notes is waiting for an answer", with Cancel, Go back to it, and Close anyway. Nothing is ever forced without a click, except in a shutdown at critical battery level.
2. **After the desktop:** the same picture stays, and `nexus-splash` takes over the screen. It listens to systemd and names the work that is really stopping: "Saving settings", "Disconnecting from Wi-Fi", "Stopping Bluetooth", "Stopping the printer service", "Writing files to disk", "Closing the encrypted disk", "Turning off". Unknown services show their own description. A step that takes over 5 seconds shows its time and limit, such as "Waiting for Docker, 12 of 90 seconds".
3. **The ring runs backwards** with the number of services still to stop, until only the dot is left. The dot fades and the PC turns off.

Updates use the same screen: "Installing update 3 of 8. Do not turn off the computer", with a real count.

Texts are short and in the system language, English and Tamil at first. Joined scripts need text shaping, so the text is drawn with the same library as the terminal. Escape shows the full technical list, and again hides it.

**Safety.** If no graphics card is ready, the program waits without holding up the start, and uses the firmware's picture (simpledrm) until the real driver loads. If it crashes, boot and shutdown go on, and disk passwords fall back to plain text. It never delays a shutdown: the picture follows the work.

**Checks:** in QEMU, frame times are logged from page flips and 99 of 100 must come exactly one refresh apart at 60 and 120 Hz; two different accents; encrypted boot with right, wrong and slow passwords; a service that hangs on purpose; an app with unsaved work; every shown line is compared with systemd's own log; no black frame in ten starts and ten shutdowns; start-up grows by less than 0.1 seconds.

## Sound effects

Short, soft sounds made for NexusOS, with one family feel. We make them ourselves, so there are no licence problems.

- **Events:** start-up, sign in, sign out, lock and unlock, notification, message, calendar reminder, alarm and timer, error, warning, question, device plugged in and out, charger in and out, low and very low battery, screenshot, recording start and stop, volume change, empty the recycle bin, download or copy finished, print finished, network lost and back.
- **Off at first:** sounds for opening, closing, minimizing and snapping windows, and for key presses. They can be turned on.
- **Settings, Sound, Sound effects**, like the Sounds window in Windows:
  - Choose a sound scheme: NexusOS, Soft, Classic or No sounds. Save your own scheme, share it as one file, and bring in others.
  - A list of every event with a play button. Pick another sound, use your own file (WAV, OGG, FLAC or MP3), or choose None.
  - One volume for effects, apart from music and calls, and one switch to mute them all.
  - Choose which speaker or earphone plays them.
  - Different notification sounds for each app.
- **Chosen by the user:** start-up is "Dawn", a warm chord that opens slowly. Screenshot is "Click and bright note".
- **More to choose from, all in the image:** start-up has Dawn, Ring, Drop, Veena, Tap, Sunrise, Sparkle and Ring in glass. Screenshot has Click and bright note, Camera, Paper snip and Wood tap. Settings lists them by name with a play button, next to "Your own file" and "None".
- **Polite:** Do not disturb, full-screen games and screen recording silence them, except alarms and very low battery. Many events at once play one sound, not twenty. Start-up sound is quiet at night and can be off.
- **For everyone:** the screen can flash instead of a sound, for people who do not hear well.
- **How:** `nexus-sounds` inside the shell plays them through PipeWire with the `event` role. Schemes follow the freedesktop sound theme format, so other apps use the same sounds. Sounds are loaded on first use, and the player closes its stream when quiet, so idle cost is zero.

**Checks:** a sound starts within 50 ms of its event, own files longer than 10 seconds are cut, a damaged file is refused with a clear message, and every event has a test.

## Terminal

It should look and feel at least as good as the terminal in Ubuntu 26.10. We compare the two side by side at the same size and scale.

- **Look:** Spline Sans Mono at 12 points, roomy line spacing and edges, soft colours that follow light and dark mode, thin yellow cursor. Tabs share the line with the window buttons.
- **Smooth:** scrolling by pixel, not by line, with trackpad momentum. The cursor glides to its new place. Resizing re-wraps text without flicker.
- **Text:** ligatures by choice, emoji in colour, and Tamil and other joined scripts drawn as whole words, not squeezed into cells.
- **Everyday:** split panes, search, clickable links and file paths, drag in files, a warning before pasting several lines, a notice when a long command ends, zoom with Ctrl+plus, and tabs that return after a restart.
- **Copy and paste:** Ctrl+Shift+C and V, and Ctrl+C copies when text is selected.
- **Safe signs:** the title line changes colour for administrator and SSH sessions.

**Everything Ubuntu's terminal (Ptyxis 50) does, ours does too.** The list comes from the version on the developer's PC, and each line gets a test.

| Area | Features |
|---|---|
| Tabs | New, close, close others, undo close, move left and right, detach into a window, pin, rename, open beside or at the end, middle-click closes, overview of all tabs (Ctrl+Shift+O), Alt+1 to Alt+0, icon and colour that show what is running |
| Windows | New window, full screen (F11), remembers size, restores tabs after a restart |
| Profiles | Name, colour palette, opacity, own command, login shell, scrollback length or no limit, scroll on output or key press, what happens when the program ends, keep the folder in new tabs, Backspace and Delete behaviour, custom links |
| Text | System or own font, line height and letter width, bold as bright, blinking text, cursor shape and blink, zoom with keys and Ctrl+scroll, which characters count as part of a word |
| Selecting | Copy, paste, select all or none, "Copied" notice, find with next, previous, match case, whole word and patterns |
| Colours | Light, dark or follow the system, many palettes with a preview |
| Containers | Open a tab inside Docker, Podman or Distrobox, and new tabs stay in that container |
| Safety | Asks before closing while something runs, keeps the PC from signing out by accident, read-only tabs, colour marks for administrator, SSH and containers |
| Alerts | Sound or flash for the bell, a notice when a long command ends |
| Other | Reset, reset and clear, tab details, every shortcut can be changed, a list of shortcuts (Ctrl+?), opened by `x-terminal-emulator` and other apps, works with a screen reader |

The same shortcuts work, so nothing has to be learned again. We write our own code; Ptyxis is GPL, so none of it is copied.

**Checks:** a key shows on screen within 15 ms, `cat` of a 100 MB file keeps scrolling without missed frames, and memory stays under 40 MB with one tab. Until it is ready, `foot` stands in with our font, spacing and colours.

## Zsh first

Zsh is the shell for every account, in our terminal, on the text console and over SSH. It works fully at first start, with nothing to install and no first-run questions.

| Feature | How |
|---|---|
| Suggestions while typing, from history | `zsh-autosuggestions` |
| Colours for commands, errors in red before Enter | `zsh-syntax-highlighting` |
| Tab menu with descriptions, ignoring case and small typos | zsh's own completion, plus `zsh-completions` if Debian has it |
| Search history, files and folders | `fzf` on Ctrl+R, Ctrl+T and Alt+C |
| Jump to folders you use often | `zoxide` as `z` |
| Prompt | Our own, no framework: folder, git branch and state, failed exit code, time of slow commands |
| History | Shared between tabs, no repeats, lines starting with a space are not saved |
| Nicer listing and viewing | `eza` as `ls` and `bat` as `cat`, only when typed by a person; scripts are not affected |
| Unknown command | Says which package has it |
| Windows habits | Ctrl+arrows by word, Ctrl+Backspace, Home and End, Shift+arrows to select in our terminal |

- The setup lives in `/usr/share/nexus/zsh` and loads from `/etc/zsh/zshrc`, so updates reach everyone. A user's own `~/.zshrc` runs later and always wins.
- Settings, Terminal can turn each feature off.
- System scripts keep using `/bin/sh` (dash), and bash stays installed, so Debian packages and copied commands still work.
- **Check:** a new shell is ready in under 100 ms.

## Fingerprint and face unlock

Built in and ready at first start, like Windows Hello. The installer and Settings offer to set them up when the hardware is there, and hide them when it is not.

**Fingerprint** uses `fprintd` from Debian with our own set-up screens. It works with every reader that `libfprint` supports; some laptop readers have no Linux driver at all.

**Face unlock** is our own Rust service, `nexus-face`, because Howdy is not in Debian 13:

- It uses the infrared camera only. Ordinary webcams are refused, because a photo can fool them.
- It compares frames with the infrared light on and off, which rejects phone screens and most prints.
- `nexus-faced` runs as its own restricted system user. A small PAM module asks it for a yes or no and never sees pictures.
- Face data stays on the computer, readable only by that service. Pictures are never saved.
- Detection and matching use small models that run on the processor, about one second per attempt. Only models with a licence that allows redistribution are used.

**Rules for both**

- The password always works. Three failed attempts mean password only.
- The first login after start-up needs the password, or the PIN where the user allowed that. A face cannot unlock encrypted data.
- After a PIN or face at the login screen the keyring opens too, once the password was used since start-up ([how, and what it gives an attacker](login-lock.md#the-keyring-after-a-pin-or-a-face)).
- Face unlock is off for administrator actions unless the user turns it on.
- We say "Face unlock" and "Fingerprint" in the product. "Windows Hello" is Microsoft's name.

A virtual machine has no such hardware. Tests use recorded frames and a virtual fingerprint reader, so a real laptop must confirm both before release. Our face unlock is not certified, and gets its own security review in phase 6.

## Theme editor and creator (later)

Not part of the first release (user, 23 December 2026). A native Rust app to
make, edit, share and load whole themes: colours for light and dark, accent,
wallpaper, icons, sounds, corners, spacing, fonts, boot and shutdown picture,
with a live preview and a contrast check. A theme is one file with data only,
never code.

**What this asks of the work now:** no fixed colours, radii, spacing or font
names in programs. Take them from `nexus-ui`'s theme, which is filled from
`nexus-config` and changes while programs run.

## Resource targets

These are goals, not measurements. Phase 0 checks whether they are realistic.

| Measure | Target |
|---|---|
| Memory for the whole system, idle at the desktop | under 600 MB |
| `nexus-comp` and `nexus-shell` together | under 180 MB |
| Processor use when idle | under 0.5% of one core, no screen redraws except the clock |
| Animation | no missed frames at 60 Hz on Intel integrated graphics |
| Desktop ready after the kernel starts, on an SSD | under 8 seconds |
| Opening one of our apps | under 300 ms |

Memory, idle processor use and app start time are measured in CI. Frame timing needs real hardware, because virtual machines do not show it accurately.

## Phases

Each phase ends with something you can run. A phase is done only when its check passes.

### Phase 0: prove the risky parts

- Build in a Debian 13 container, so programs match the target system.
- Small `nexus-comp` that runs inside a window on the current desktop, showing one real app with an open and close animation.
- One iced panel with the prototype's task bar. Measure memory with software and GPU drawing.
- **Check:** decide on iced. If one panel needs more than 60 MB, compare Slint before going further.

### Phase 1: a real window manager

- Keyboard, mouse, trackpad, several monitors, fractional scaling.
- Move, resize, snap, maximize, minimize, workspaces, clipboard, Xwayland.
- Every phase 1 shortcut in the table above.
- `nexus-motion`, including three- and four-finger gestures and hot corners.
- **Check:** log in to it from a text console and use Firefox and a terminal for a full day without a crash.

### Phase 2: the shell

- Top bar, task bar, Start, centred search, quick settings, notifications, workspace switcher, overview, clipboard history, emoji panel, animated status icons, device batteries, and screens (Win+P).
- Live data from NetworkManager, BlueZ, PipeWire, UPower and logind.
- `nexus-session` starts and restarts everything.
- **Check:** connect to Wi-Fi, change volume and brightness, and suspend, all from the shell. Kill the shell and lose no windows.

### Phase 3: boot, login and lock

- `nexus-splash`, greeter, lock screen, and the hand-offs between them.
- Password, PIN, fingerprint and infrared face unlock, all in the ISO. See "Fingerprint and face unlock".
- **Check:** film a boot on a real computer and find no black frame between splash and desktop. If the lock screen crashes, the screen stays locked.

### Phase 4: apps

**After the first test release** (decided 24 December 2026): casting, network boost, face unlock, the theme editor and RDP. The first release does not show switches for them.

Order: Terminal, Settings, Files, Text editor, Task manager, Calculator, Photos, Music, Calendar, Weather, then casting, Network boost and the accessories: snip and screen recorder, clock and timers, disks, archive opener and printers. The app manager and store come right after Files.

- Tabs and window buttons share one line, as in the prototype.
- Calculator: [calculator.md](calculator.md).
- Terminal uses the `alacritty_terminal` library. Music uses GStreamer.
- Weather needs an online service, so it asks before using location.
- **Check:** every control in the prototype either works or has been removed. No fake data.

### Phase 5: install and update

- `.deb` packages and a signed repository.
- ISO with `nexus-splash`, greetd and the real session, replacing the labwc demo.
- `nexus-installer`, our own in Rust, as easy as Windows setup: language, Wi-Fi, where to install, your account, install, restart.
- "Install beside Windows" is one choice. It shrinks the Windows partition, keeps the Windows boot files, and adds both systems to the boot menu. It stops if BitLocker is on, Windows is hibernated, or the disk has errors.
- The installer shows every disk change in plain words and writes nothing until the user confirms. Tests use virtual disks only.
- The hardware clock uses local time (`timedatectl set-local-rtc 1`), so Windows and NexusOS show the same time.
- The installed system has no default password and no password-free admin access.
- **Check:** the ISO boots in QEMU, installs to an empty virtual disk and beside a Windows-style virtual disk, and both start afterwards. A spare real disk comes later.

### Phase 6: ready for others

- Accessibility, languages and input methods.
- Test on Intel, AMD and NVIDIA.
- Security review of the lock screen, greeter and installer.
- **Check:** the resource targets are met on real hardware.

## Main risks

| Risk | Response |
|---|---|
| The window manager is the hardest part | Build it first, and keep labwc as the fallback session until phase 2 passes |
| iced uses too much memory, or lacks screen-reader support | Measure in phase 0; `nexus-ui` lets us switch |
| NVIDIA graphics | Support Intel and AMD first; test NVIDIA in phase 6 |
| HDR depends on new code and drivers | Last phase, off by default; normal colours never depend on it |
| Too many apps at once | Until ours are ready, include existing Debian apps |
| "Done" without working | Mark work done only after its phase check passes on a running system |

## First pieces of work

All six are done.

1. Correct `TODO.md`, the README and the kernel manifest so they match reality.
2. Add the Debian 13 build container and use it in CI.
3. Move the prototype's colours, sizes and motion values into `shell-core`.
4. Create `nexus-motion` with tests.
5. Create `nexus-comp` running in a window, with one app and the open and close animation.
6. Build the task bar panel and measure it.
