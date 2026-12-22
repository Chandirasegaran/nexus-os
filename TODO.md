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
- [ ] `greetd` JSON-over-IPC framing (`4-byte LE length + JSON`) & state machine with mock transport
- [ ] Windows Hello-ready auth state machine (Fingerprint `fprintd` + IR Face Unlock + Password/PIN fallback + lockout)
- [ ] Lock screen mode (`--lock` / `ext-session-lock-v1` hook)
- [ ] `nexus-session` supervisor with crash-restart backoff & circuit breaker
- [ ] Unit + edge-case tests passing & commit M3

## M4 — Core Apps Tier 1 (Built from Scratch)
- [ ] `apps/nexus-files`: Real FS engine (history, tabs, dual-pane, sort, hidden, recursive search, copy/move/rename/mkdir/mkfile, conflicts, trash/restore/empty, undo/redo, perms, SHA-256)
- [ ] `apps/nexus-terminal`: `zsh` by default, fast `.zshrc` generator, scrollback buffer, command history, tab completion
- [ ] `apps/nexus-calc`: Standard + scientific recursive-descent expression parser, constants, history tape, error edge cases
- [ ] `apps/nexus-taskman`: Linux `/proc` parser (CPU%, RAM, loadavg, uptime, process list, sort/filter, startup apps)
- [ ] Unit + edge-case tests passing & commit M4

## M5 — Accessories & Settings (Ubuntu Desktop Minimal Parity)
- [ ] `apps/nexus-settings`: Personalization, Taskbar, Biometrics, Security, Drivers, Display, TOML-style config save/load
- [ ] `apps/nexus-notes`: Tabbed editor buffer, dirty state, line/col, word count, find/replace, undo/redo
- [ ] `apps/nexus-photos`: Gallery index, zoom/pan clamp, rotation, slideshow wrap, PNG/JPEG dimension reader
- [ ] `apps/nexus-snip`: Region/window/full capture geometry clipping, timestamp filenames, `grim` command builder
- [ ] `apps/nexus-clock`: Countdown timer, stopwatch with laps, alarm matcher, timezone offsets
- [ ] `apps/nexus-disks`: Partition & device model, human size formatting, SMART health classifier
- [ ] Unit + edge-case tests passing & commit M5

## M6 — Security & Keyring Defaults
- [ ] Default `nftables` firewall ruleset (deny incoming, allow loopback/established/outgoing)
- [ ] AppArmor notes/profile template, `unattended-upgrades`, `systemd-resolved` DoT, Secret Service keyring config
- [ ] PAM biometric snippet (`fprintd` + IR face + password fallback)
- [ ] Security config validation tests in `shell-core` & commit M6

## M7 — Kernel 7.4 & Selective Hardware Driver Engine
- [ ] `crates/nexus-drivers`: PCI/USB modalias parser & selective Debian firmware/driver resolver
- [ ] `config/kernel/`: Linux 7.4 default + Linux 7.3 LTS fallback build manifests
- [ ] Edge-case tests (unknown modalias, dual-GPU, biometrics, deduping) & commit M7

## M8 — Dual-Boot Ubuntu-Style Installer (`nexus-installer`)
- [ ] `apps/nexus-installer`: 10-step Ubuntu-style wizard state machine
- [ ] Dual-boot partition planner (detect Windows NTFS + EFI ESP, safe shrink math, refuse ESP wipe, LUKS2 option)
- [ ] GRUB2 `os-prober` dual-boot config generator & dry-run CLI
- [ ] Extensive partition & safety edge-case tests & commit M8

## M9 — Debian `live-build` ISO Pipeline & Final Verification
- [ ] `distro/live-build/`: package lists, hooks, `build-iso.sh`, README
- [ ] Full `cargo test --workspace` passing with zero warnings
- [ ] Update `TODO.md` to 100% done & final commit
