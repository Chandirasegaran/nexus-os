# NexusOS Build & Test TODO Tracker

> Autonomous overnight build log — every milestone is implemented from scratch in Rust, tested with unit + edge-case tests, and committed to Git.

## M1 — Foundation, Branding & Pure-Glyph Icons
- [x] Scaffold `nexus-os` Cargo workspace
- [x] Design 24 ground-up pure-glyph SVGs (no background tile, no outline box, 12.4 KB total)
- [x] Replace Windows-like 4-pane Start icon with original Nexus Orbital "N" Node (`assets/icons/apps/start.svg`)
- [x] Embed all SVGs in `crates/shell-core` via `include_bytes!()` with unit tests
- [x] Init Git repo, `.gitignore`, and commit M1

## M2 — Shell Core & Windows 11-Style Taskbar
- [x] `crates/nexus-taskbar`: Center/Left align, pinned apps, running groups, minimize/restore/focus, Task View, Widgets, Show Desktop
- [x] `crates/nexus-launcher`: FreeDesktop `.desktop` parser + fuzzy Start Menu search engine + edge-case tests
- [x] `crates/nexus-control-center`: Wi-Fi, BT, Night Light, Dark/Light theme, clamped volume/brightness, accent color
- [x] `crates/nexus-notifications`: `org.freedesktop.Notifications`-compatible queue, DND, TTL expiry, history cap
- [x] Unit + edge-case tests passing & commit M2

## M3 — Display Manager (`nexus-greeter`) & Session (`nexus-session`)
- [x] `greetd` JSON-over-IPC framing (`4-byte LE length + JSON`) & state machine with mock transport
- [x] Windows Hello-ready auth state machine (Fingerprint `fprintd` + IR Face Unlock + Password/PIN fallback + lockout)
- [x] Lock screen mode (`--lock` / `ext-session-lock-v1` hook)
- [x] `nexus-session` supervisor with crash-restart backoff & circuit breaker
- [x] Unit + edge-case tests passing & commit M3

## M4 — Core Apps Tier 1 (Built from Scratch)
- [x] `apps/nexus-files`: Real FS engine (history, tabs, dual-pane, sort, hidden, recursive search, copy/move/rename/mkdir/mkfile, conflicts, trash/restore/empty, undo/redo, perms, SHA-256)
- [x] `apps/nexus-terminal`: `zsh` by default, fast `.zshrc` generator, scrollback buffer, command history, tab completion
- [x] `apps/nexus-calc`: Standard + scientific recursive-descent expression parser, constants, history tape, error edge cases
- [x] `apps/nexus-taskman`: Linux `/proc` parser (CPU%, RAM, loadavg, uptime, process list, sort/filter, startup apps)
- [x] Unit + edge-case tests passing & commit M4

## M5 — Accessories & Settings (Ubuntu Desktop Minimal Parity)
- [x] `apps/nexus-settings`: Personalization, Taskbar, Biometrics, Security, Drivers, Display, TOML-style config save/load
- [x] `apps/nexus-notes`: Tabbed editor buffer, dirty state, line/col, word count, find/replace, undo/redo
- [x] `apps/nexus-photos`: Gallery index, zoom/pan clamp, rotation, slideshow wrap, PNG/JPEG dimension reader
- [x] `apps/nexus-snip`: Region/window/full capture geometry clipping, timestamp filenames, `grim` command builder
- [x] `apps/nexus-clock`: Countdown timer, stopwatch with laps, alarm matcher, timezone offsets
- [x] `apps/nexus-disks`: Partition & device model, human size formatting, SMART health classifier
- [x] Unit + edge-case tests passing & commit M5

## M6 — Security & Keyring Defaults
- [x] Default `nftables` firewall ruleset (deny incoming, allow loopback/established/outgoing)
- [x] AppArmor notes/profile template, `unattended-upgrades`, `systemd-resolved` DoT, Secret Service keyring config
- [x] PAM biometric snippet (`fprintd` + IR face + password fallback)
- [x] Security config validation tests in `shell-core` & commit M6

## M7 — Kernel 7.4 & Selective Hardware Driver Engine
- [x] `crates/nexus-drivers`: PCI/USB modalias parser & selective Debian firmware/driver resolver
- [x] `config/kernel/`: Linux 7.4 default + Linux 7.3 LTS fallback build manifests
- [x] Edge-case tests (unknown modalias, dual-GPU, biometrics, deduping) & commit M7

## M8 — Dual-Boot Ubuntu-Style Installer (`nexus-installer`)
- [x] `apps/nexus-installer`: 10-step Ubuntu-style wizard state machine
- [x] Dual-boot partition planner (detect Windows NTFS + EFI ESP, safe shrink math, refuse ESP wipe, LUKS2 option)
- [x] GRUB2 `os-prober` dual-boot config generator & dry-run CLI
- [x] Extensive partition & safety edge-case tests & commit M8

## M9 — Debian `live-build` ISO Pipeline & Final Verification
- [x] `distro/live-build/`: package lists, `build-iso.sh`, `README.md`
- [x] Full `cargo test --workspace` passing with zero warnings
- [x] Update `TODO.md` to 100% done & final commit

## M10 — Native GTK4 GUI, Apps Manager, QA Security Fixes, 10k Icon Library & ISO/QEMU Verification
- [x] `apps/nexus-apps`: `.deb` / `.AppImage` / `.tar` manager + hardened `uninstall_command` (`--` separator, reject `/opt/`, `/home/`, `..`, `\0`)
- [x] `apps/nexus-desktop-gui`: GTK4 shell + 8 views, pre-rendered `assets/icons-png/` (24× 64×64 PNGs with `currentColor` → `#e2e8f0`), `gdk::Texture::from_bytes` + `Image::from_paintable` (zero deprecation warnings), dark Fluent `SearchEntry` CSS, dry-run Uninstall preview bar
- [x] Captured & visually verified all 8 screenshots (`files.png`, `apps.png`, `settings.png`, `calc.png`, `terminal.png`, `taskman.png`, `greeter.png`, `installer.png`) under `xvfb-run`
- [x] `tools/icon-gen/generate_icons.py` → 10,000 pure-glyph SVG icon library (`assets/icon-library/NexusOS-Icons/`; generated SVGs gitignored, generator + `MANIFEST.json` + `index.theme` committed)
- [x] QA & security fixes: `nexus-calc` `parse_pow`/`parse_unary` depth guard (stack-overflow DoS), `nexus-drivers` NVIDIA `10de` modalias offset fix, `nexus-files` symlink escape/cycle + self-copy + restore ordering, `nexus-apps` `rm -rf`/option-injection guards, `nexus-settings` strict hex validation, `nexus-installer` device path tightening
- [x] Verified Plymouth PNGs (3/3 valid) and WAV system sounds (10/10 valid); updated `nexusos.list.chroot` (`Linux 7.3 LTS`, `plymouth`, `plymouth-themes`, `systemd-resolved`)
- [x] Built real 12 MB hybrid BIOS+UEFI bootable verification ISO (`grub-mkrescue`/`xorriso`) and verified GRUB 2.12 + ISO9660/RockRidge asset reads headless in `qemu-system-x86_64` (exit 0; full live kernel boot blocked in sandbox due to empty `/boot` and missing `live-build`)

