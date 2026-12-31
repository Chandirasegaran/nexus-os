# Progress

Last updated: 29 December 2026, on branch `main`, after release 0.1.2. The design is in [docs/PLAN.md](docs/PLAN.md). What to do next, with priorities, is in the [GitHub issues](https://github.com/Chandirasegaran/nexus-os/issues); this file is the state of what is there.

"Done" means it passed its tests on a virtual screen or in a virtual machine.
**It has run on few real computers**, and most parts were never measured there.

| Phase | State |
|---|---|
| 0. Prove the risky parts | Done |
| 1. Window manager | Done in QEMU; real graphics cards need more testing |
| 2. Shell | Done in QEMU |
| 3. Boot, login, lock | Done in QEMU; face unlock is built and was never measured with real faces |
| 4. Apps | Done |
| 5. Install and update | Done: installer, our signed source, updates from Settings. Restore points built, not yet tried on a real computer |
| 6. Ready for others | Touch, turned screens and HDR built; accessibility and translations hardly started |

## Done

- [x] Window manager: snapping, workspaces, overview, shortcuts, gestures, several monitors, touch, turned screens
- [x] Joined windows: one button or Win+J shares the space without overlapping ([how](docs/joined-windows.md))
- [x] Shell: bars, Start, search, notifications, clipboard, emoji, quick settings, Win+P, sounds, in-use marks, on-screen keyboard
- [x] Boot animation, shutdown screen, login and lock screens, PIN, fingerprint, password window
- [x] The keyring opens after signing in by PIN or face ([how](docs/login-lock.md#the-keyring-after-a-pin-or-a-face))
- [ ] The same on a real computer: sign in by PIN and by face, open Brave
- [x] Settings, with categories, search, the shortcuts page and printers
- [x] Apps: Files, Terminal, Text editor, Calculator, Photos, Music, Calendar, Clock, Weather, Snip and recorder, Task manager, App manager, Archive opener
- [x] Bundled: Firefox, GParted, VLC, Disk Usage Analyzer
- [x] Disk warnings: a failing or nearly full disk is told in time, health and temperature on the Disks page (docs/disk-warnings.md)
- [ ] Disk warnings on real hardware: SATA, NVMe and USB disks, a disk asleep, `/boot` of an encrypted install
- [x] File chooser, printing and screen sharing for other programs
- [x] Installer: erase, beside Windows or Linux, by hand, encrypted; clock in local time
- [x] Backup in Settings: your folders to a USB disk or a folder, older versions, optional password, bring files back ([docs/backup.md](docs/backup.md)); tested with image files and pretend disks only. Network folders are not offered yet, and the run when a disk is plugged in is untried
- [x] `cargo audit`: no known vulnerability in our crates (25 December)
- [x] Boot menu in Settings: order, default, names, hiding, waiting time, restart into, scan, restore ([docs/boot-menu.md](docs/boot-menu.md)); in virtual machines only, not on a real computer, not with Secure Boot
- [x] Mouse pointer: the busy circle turns (slower with "Less motion"), sharp on scaled screens, the same theme and size for programs the window manager starts; sharpness on a real screen and the graphics card's cursor plane not tried. No busy sign yet while a program starts

- [x] Nothing installs by itself unless switched on; what does keeps an undo ([docs/upgrades.md](docs/upgrades.md#what-installs-by-itself)). Tried with made-up archives in a container; not on Debian 13 itself, not on a real computer, and the boot menu's undo of such an install not booted

## Open from the first releases


- [ ] Turned screen on the real graphics path, and a PIN in the password window (steps are in `tools/iso/login_test.py`)
- [ ] Memory of the whole system, idle at the desktop, against the 600 MB limit
- [ ] Rest of the security review: `debsecan` on the image, the rule for adding a fingerprint, automatic updates, undo of a bad update
- [ ] Soak test: hours of use, sleep, low memory, full disk, power cut. The stress test once showed growing memory on a busy machine and none when alone
- [ ] Trademark search for the name and the logo
- [ ] Video tour

## Newer parts

- [x] Casting to Chromecast, Cast speakers and DLNA televisions, tried against pretend receivers ([docs/casting.md](docs/casting.md))
- [ ] Casting: Miracast and AirPlay speakers (the code is there, switched off)
- [x] HDR and 10-bit colour, off at first ([docs/hdr.md](docs/hdr.md)); no HDR screen tried
- [ ] Network boost over several connections: sharing by speed, silent lines and metered lines are built (docs/network-boost.md); open: gain depends on chance (11 of 30 batches reach the plan's figure), try two real lines, IPv6
- [ ] One large download over every network (docs/downloads.md): `nexus-get`,
      its window and the Firefox add-on are built; open: **Mozilla's signature
      for the add-on** (the owner's account; without it Firefox gets nothing),
      a run of the add-on in Firefox ESR, two real lines, Chrome
- [ ] Face unlock with an infrared camera: built, shown only in a build with the
      models; needs a real computer and its thresholds measured, at 30 to 100 cm
      ([docs/face-unlock.md](docs/face-unlock.md))
- [ ] Remote desktop, both ways
  - [x] Others connect to this computer (`docs/remote-desktop.md`); tried in containers only
  - [ ] Try on real computers and networks, with Windows and phone clients
  - [ ] Sound, other screens, resize, sign in when nobody is signed in
  - [ ] Whole frames: a screen larger than 8 MB comes in strips (`docs/remote-desktop.md`)
- [x] Digital wellbeing: time by app, app limits, Focus, breaks, evening (`docs/wellbeing.md`)
- [x] Digital wellbeing: the grey picture in the evening
- [x] Memory runs out: a warning, and the program that fills it is paused; nothing is
      closed by NexusOS (`docs/low-memory.md`); tried in containers and one emulated
      virtual machine
  - [ ] Try on Debian 13 on a real computer: heavy daily use, the live system, an update
- [ ] Theme editor
- [ ] Kit for building apps
- [x] Updates of NexusOS from our signed source, with channels and a slow start ([docs/upgrades.md](docs/upgrades.md))
- [ ] New versions installed on restart, a new Debian base
- [ ] Restore point before a new version, "Go back" in the boot menu ([docs/upgrades.md](docs/upgrades.md), step 3): built; `tools/iso/restore-test.sh` still has to pass, then a real computer and Secure Boot

## Known limits

- An alarm does not wake a sleeping computer
- The setup's list of details is in English when Tamil is chosen
- The clock of the live session can be off by the time zone until the network corrects it; an installed system is right
- Alt+Tab does not work from the on-screen keyboard
- GParted stays dark in light mode
- The terminal has no screen reader or pictures (sixel, kitty)
- No screen reader or magnifier for the desktop
- A power cut while Windows is being shrunk can leave its disk needing `chkdsk`

## Needs a real computer

- [ ] Intel, AMD and NVIDIA graphics; an HDR monitor
- [ ] Wi-Fi, Bluetooth, sound, webcam, a printer
- [ ] Trackpad, touch screen, sleep, lid, battery life
- [ ] Fingerprint reader
- [ ] The turning pointer on the cursor plane
- [ ] First target: Lenovo Yoga Slim 7i, as a third system beside Windows and Pop!_OS
