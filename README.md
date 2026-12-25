# NexusOS

A light Linux desktop on Debian 13, with its own window manager, shell, apps and installer, all written in Rust. The Windows shortcuts work, and it installs next to the Windows or Linux you already have.

**This is a test version.** It has been tested in virtual machines and hardly on real computers. Keep a backup of anything you care about before you install it.

- [Download](https://github.com/Chandirasegaran/nexus-os/releases): the ISO file and its checksum
- [Upgrades](docs/upgrades.md): how a new version will reach you, and how to undo one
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
