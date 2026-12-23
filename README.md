# NexusOS

A light, Debian-based desktop system written in Rust. It is in early development and cannot be installed yet.

- [Build plan](docs/PLAN.md): decisions, phases and resource targets
- [Progress](TODO.md): what works today
- [Prototype](prototypes/desktop/README.md): how the finished desktop should look and behave

## Build and test

You need Docker. Everything is built inside a Debian 13 container, so programs match the target system.

```bash
tools/dev/run.sh cargo test --workspace
```

The first run builds the container, which takes a few minutes.

## Layout

- `crates/`: window manager, shell, login, session and shared libraries
- `apps/`: one folder per app
- `config/`: system settings for the installed OS
- `assets/`: icons, sounds, wallpapers and the boot theme
- `tools/dev/`: build container
