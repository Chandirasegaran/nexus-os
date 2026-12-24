# Progress

Last updated: 23 December 2026, on branch `claude-version`. The design is in [docs/PLAN.md](docs/PLAN.md).

"Done" means it passed a test in a virtual machine or on a virtual screen. **Nothing has run on a real computer yet.**

| Phase | State |
|---|---|
| 0. Prove the risky parts | Done |
| 1. Window manager | Done in QEMU, real hardware left |
| 2. Shell | Being built |
| 3. Boot, login, lock | Boot animation done, rest not started |
| 4. Apps | Terminal being built, rest not started |
| 5. Install and update | Installer engine works, no screens yet |
| 6. Ready for others | Not started |

## Completed

### Window manager (`nexus-comp`, `nexus-motion`, `nexus-ipc`, `nexus-session`)

- [x] Windows with title bars, shadows, rounded corners, open and close animations
- [x] Move, resize, snap to halves and quarters, shared edge between two snapped windows
- [x] Workspaces, overview, Alt+Tab, hot corners, show desktop
- [x] Phase 1 Windows shortcuts, with a file to change them
- [x] Trackpad gesture logic, tested with made-up input
- [x] Firefox and older X11 programs
- [x] Clipboard, screen capture, and a screen lock that holds if the lock program crashes
- [x] Runs on a screen without another desktop under it, second monitor plug and unplug, console switching
- [x] Restarts itself and the task bar after a crash; windows survive a task bar crash
- [x] Draws nothing when idle

### Shell, first part (`nexus-shell`, `nexus-ui`, `nexus-config`)

- [x] Top bar with calendar, task bar with pins, menus and previews by title
- [x] Start and search, with sums, unit changes and files; 13 MB of memory
- [x] Notifications, clipboard history, emoji panel, Run, Win+X, snap layouts
- [x] Workspace maps that show only while dragging or switching
- [x] Light and dark mode with two icon sets; other programs keep their own icon
- [x] Boot animation that opens into the desktop, seen in QEMU

### Terminal (`nexus-terminal`)

- [x] Tabs, split panes, profiles, palettes, find, links, containers, paste warnings: 84 of 84 screen checks
- [x] 60 pictures a second in fast output, 0 wakeups when idle, 21 MB of memory
- [ ] Missing: dropping files in, screen reader, pictures (sixel, kitty)

### System image

- [x] Boots in QEMU with UEFI, BIOS and Secure Boot, into our desktop
- [x] Boot animation, with no black flash before the desktop (4 of 4 runs)
- [x] Debian's redistributable firmware for Wi-Fi, Bluetooth, sound and graphics
- [x] Zsh with suggestions, colours, history search and our own prompt
- [x] Hardware clock in local time, for dual boot
- [x] No default password; live user exists only in the live session
- [x] Boots from a USB stick image
- [x] Kernel 7.3.4, developer tools, office and Tamil fonts, 1.5 GB in size
- [x] Firefox shows minimize, maximize and close

### Installer engine (`nexus-installer`, commands only)

- [x] Erase a disk, encrypted disk, use free space, choose partitions by hand
- [x] Install beside a pretend Windows: files unchanged, both systems start
- [x] Installed system starts from its disk into our desktop, also encrypted
- [x] Refuses BitLocker, hibernated, damaged or too full Windows disks without writing anything

### Measured in QEMU (software graphics)

| Measure | Result | Target |
|---|---|---|
| Memory, whole system idle at the desktop | 402 MB | under 600 MB |
| Window manager and shell | 107 MB | under 180 MB |
| Kernel start to desktop | 5.1 s | under 8 s |
| Frames drawn when idle | 0 | 0 |

## In progress

- [ ] New logo, Power ring: files, Start button and boot animation are made, not yet seen on an ISO. Trademark search before the release
- [ ] `nexus-splash`: boot ring in step with the screen, theme colours, shutdown screen with live text
- [ ] `nexus-system`: Wi-Fi, hotspot, Bluetooth, sound, songs, power and system sounds, the part behind quick settings

## Pending

### Asked for on 24 December, after the first stable image

- [ ] Settings page for keyboard shortcuts: see all, search, change, switch off, warn when keys are taken, reset one or all
- [ ] Short animations in every app where things now switch flat (pages, sheets, menus, lists, tabs): 0.1 to 0.2 s, in step with the screen, off with "reduce motion", no frames when idle

### Known problems

- [ ] A power cut while Windows is being shrunk can leave its disk needing `chkdsk`. Files were unharmed in the test. The installer now refuses on battery and asks for a backup
- [ ] No dots appear while typing the disk password at boot. Fix written, not tested yet
- [ ] X11 support starts with the desktop instead of on first use, about 39 MB
- [ ] A window manager stress test levels off at 85 to 174 MB. Check on a real graphics chip

### Phase 2: shell, first part, left over

- [ ] Check the weather service, picture wallpapers, and wallpaper and task bar for each monitor
- [ ] Task bar previews with live pictures, right-click menu on the wallpaper
- [ ] Window title bars in dark mode

### Phase 2: shell, second part

- [ ] Quick settings, all in one panel: song controls, sound output, volume for each app, Wi-Fi, Bluetooth, VPN, brightness
- [ ] Hotspot that works while Wi-Fi is connected
- [ ] Animated status icons, earphone battery levels
- [ ] Screens with Win+P
- [ ] Sound effects, with schemes and a sound for each event you can change, like Windows
- [ ] Laptop battery, power modes, lid, brightness and other keys, night light
- [ ] Screen sharing and file-picker portals, so calls in Firefox can share a window or a screen
- [ ] In-use marks for camera, microphone, screen sharing and location, with a list, stop buttons and off switches

### Phase 3: boot, login and lock

- [x] No blank screen at boot: start-up file 218 MB to 49 MB, boot menu in our look, hidden unless needed. Tested in QEMU with BIOS, UEFI, Secure Boot, live, installed, encrypted
- [ ] Splash: 2 to 3 late frames in some runs (test "main" passes only sometimes); 0.03 s black when the graphics driver takes over in QEMU
- [ ] Boot menu with other systems: choose an entry in a test and look at it

- [ ] Login screen and lock screen in our look
- [ ] Fingerprint set-up and unlock
- [ ] Face unlock with an infrared camera

### Phase 4: apps

- [ ] Settings, Files
- [ ] App manager: `.deb`, AppImage and archives, updates, uninstall, store
- [ ] Calculator, see `docs/calculator.md`
- [ ] Text editor, Task manager, Photos, Music, Calendar, Weather
- [ ] Snip, screen recorder, clock, disks, archive opener
- [ ] Printers: page in Settings, print window, Save as PDF (see `docs/printing.md`); not yet tried with a real printer or scanner
- [ ] Casting with Win+K: Miracast, Chromecast, DLNA and AirPlay speakers, and this PC as a wireless screen
- [ ] Network boost, with the browser add-on
- [ ] Variable refresh rate, two graphics chips, docking

### Phase 5: install and update

- [ ] Installer screens, as easy as Windows
- [ ] Get Microsoft fonts, or use the ones from the user's Windows
- [ ] Repeat all install tests on the ISO with the desktop
- [ ] `.deb` packages and a signed update repository

### Phase 6: ready for others

- [ ] HDR, 10-bit colour, monitor profiles
- [x] Touch, pen, rotation (on-screen keyboard for the whole desktop in `nexus-shell` and `docs/on-screen-keyboard.md`, lock-screen keyboard still pending)
- [ ] Screen reader, magnifier, Tamil translation of our apps
- [ ] Security review of lock, login, face unlock and installer

### Before the first release: fit for daily office work

- [ ] Security review with fixes: login, lock, face and finger unlock, every root helper and polkit rule, firewall, installer, update path, IPC sockets, files that programs download or open
- [ ] Known security holes: `cargo audit` for our crates, `debsecan` for the image; automatic security updates of Debian and Firefox
- [ ] A bad update can be undone from the boot menu; the last working kernel stays
- [ ] Soak test in QEMU: hours of use, suspend, low memory, full disk, power cut while writing and while updating
- [ ] All install tests again with the final image, on BIOS, UEFI, Secure Boot and encrypted
- [ ] fastfetch with our logo: number 1 of `prototypes/status/fastfetch.html`, number 7 in narrow windows
- [ ] Dark mode is the default everywhere. Done: desktop, our apps, boot menu. Open: GTK and Qt programs, Firefox, login, installer
- [ ] Boot menu: newest GRUB that Debian signs, so Secure Boot keeps working, with our dark look
- [ ] Third system beside Windows and Pop!_OS: tested in QEMU with a disk that has both; Pop!_OS starts through its own systemd-boot, Windows through its own boot manager; neither one's files or boot entries change; removing NexusOS brings the old state back
- [ ] First target laptop, Lenovo Yoga Slim 7i with Intel Core Ultra (Meteor Lake): graphics (i915 or xe), SOF sound firmware, Intel Wi-Fi and Bluetooth, infrared camera, high-resolution 120 Hz screen with scaling, sleep (s2idle), battery limit, keys
- [ ] Password window when a program asks for administrator rights (polkit), in our look, on a dimmed screen that other programs cannot read or click

### Remote desktop (RDP), after the main apps

- [ ] App to connect to Windows and other RDP computers
- [ ] Let others connect to this computer: off by default, own password, private networks only

### Later: theme editor and creator

- [ ] App to make, edit, save, share and load whole themes: colours, wallpaper, icons, sounds, corners, boot picture

### Needs a real computer

- [ ] Intel, AMD and NVIDIA graphics
- [ ] Wi-Fi, Bluetooth, sound, webcam, printer
- [ ] Trackpad, sleep, lid, battery life
- [ ] Fingerprint reader and infrared camera
- [ ] HDR monitor
- [ ] Casting to a real Miracast TV and a real Chromecast
- [ ] Dual boot with a real Windows, on a spare disk, after a backup

## Final goal

- [ ] The full ISO boots and installs in QEMU, alone and beside Windows, with everything above in phases 2 to 5
- [ ] Video tour of the finished system, recorded from the final ISO
- [ ] GitHub release with the ISO, its checksum, the video and release notes. No GitHub Actions run

### Calculator, second part

- [ ] Money (GST, EMI, tip, currency), graphs, keep on top, key and answer motion, screen reader, 100 to 200 % scale checked, labels in Tamil

### Files, second part

- [ ] File chooser for other apps, administrator mode, cloud drives, AppImage to the app manager
- [ ] Clipboard and drag and drop with Firefox and GTK programs, both ways
- [ ] Phones, network shares, real UDisks2 with LUKS and eject
- [ ] 100,000 files: first rows in 0.3 s (now 1.2 s), scrolling measured
- [ ] Sparse files stay sparse; names that are not UTF-8 in zip and 7z; undo after a restart

### New look for Settings and the installer (asked for on 24 December)

- [ ] After the editor, installer, search panel and lock screen are in: prototype, then build. See docs/settings-setup-look.md
- [ ] Settings with a home page, categories and two levels, like the one in Windows
- [ ] Modern setup window with cards, a live disk picture and the ring as progress
- [ ] Animated icons of our own, drawn natively
