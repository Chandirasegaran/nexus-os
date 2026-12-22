# NexusOS

A minimal, fast, security-first **Debian-based floating desktop environment** built in **Rust**, targeting **Linux 7.4** (with **Linux 7.3 LTS** fallback), **Windows Hello-ready biometric unlock** (Fingerprint + IR Face Unlock), **24 ground-up pure-glyph SVG icons**, a **`zsh`-by-default Terminal**, and an **Ubuntu-style dual-boot installer** with selective hardware-only driver installation.

## Workspace Layout
- `crates/shell-core` — Embedded 24-icon pure-glyph SVG loader (~12.4 KB total), theme tokens, config, security policy validator
- `crates/nexus-taskbar` — Windows 11-style centered taskbar state engine (Center/Left, Flyouts, Show Desktop)
- `crates/nexus-launcher` — FreeDesktop `.desktop` parser & fuzzy Start Menu search engine
- `crates/nexus-control-center` — Quick Settings engine (Wi-Fi, BT, Airplane mode, Night Light, clamped Vol/Bri)
- `crates/nexus-notifications` — Notification daemon engine (DND, critical bypass, TTL, history cap)
- `crates/nexus-greeter` — `greetd` IPC wire framing + Windows Hello biometric auth & lockout state machine
- `crates/nexus-session` — Supervised shell daemon orchestrator with exponential backoff & circuit breaker
- `crates/nexus-drivers` — Selective PCI/USB modalias hardware-matched driver & firmware resolver
- `apps/nexus-files` — Real-FS File Explorer engine (tabs, history, sort, hidden, search, conflicts, trash/restore, undo, FIPS SHA-256)
- `apps/nexus-terminal` — Terminal engine with `zsh` default & fast `.zshrc` generator
- `apps/nexus-calc` — Standard + scientific recursive-descent calculator
- `apps/nexus-taskman` — Real Linux `/proc` parser & Task Manager data engine
- `apps/nexus-settings` — User settings & INI config persistence
- `apps/nexus-accessories` — Notes, Photos (PNG IHDR parser), Snip (`grim` geometry), Clock, Disks (SMART health)
- `apps/nexus-installer` — 11-step Ubuntu-style dual-boot installer wizard, safe ESP-reusing partition planner, GRUB2 `os-prober` config

## Quick Test
```bash
cargo test --workspace
cargo run -p nexus-installer
cargo run -p nexus-greeter -- --lock
```

## Status
All milestones **M1–M9** core engines, configs, and test suites are implemented and tracked in [TODO.md](TODO.md).
Next step on a Debian/Wayland target: attach the `iced` / `iced_layershell` / `zbus` / `greetd_ipc` GUI & system transport adapters to each engine crate.
