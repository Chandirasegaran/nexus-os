<h1 align="center">NexusOS</h1>

<p align="center">
  A light Linux desktop, written from scratch in Rust on Debian 13.<br>
  Your Windows shortcuts work, and it installs next to the system you already have.
</p>

<p align="center">
  <a href="https://nexusos.chandirasegaran.dpdns.org"><b>Website</b></a> ·
  <a href="https://github.com/Chandirasegaran/nexus-os/releases"><b>Download</b></a> ·
  <a href="#install">Install</a> ·
  <a href="#build-and-test">Build</a> ·
  <a href="https://github.com/Chandirasegaran/nexus-os/issues">Report a problem</a>
</p>

![The NexusOS desktop](docs/images/desktop.webp)

> [!WARNING]
> **NexusOS is a test version.** It has been tested in virtual machines and hardly on real computers. Back up what you care about before you install it.

## What it is

The window manager, the task bar, the login, the installer and most of the apps are our own native Rust programs. No part of the desktop is a web page. Debian supplies the base underneath, with its packages and security updates.

| | |
|---|---|
| ![Start menu and search](docs/images/start.webp) **Start:** press Win, type, press Enter | ![Windows side by side](docs/images/snap.webp) **Snap:** Win and the arrow keys |
| ![Files](docs/images/files.webp) **Files:** tabs, search and archives | ![Terminal](docs/images/terminal.webp) **Terminal:** tabs, splits, zsh ready to use |
| ![Settings](docs/images/settings.webp) **Settings:** everything in one place | ![Installer](docs/images/setup.webp) **Installer:** beside Windows or Linux |

## Features

- **Desktop:** task bar, Start, search, snapping, workspaces, quick settings, notifications, dark and light mode
- **Shortcuts:** clipboard history (Win+V), emoji (Win+.), snipping and screen recording (Win+Shift+S), screens (Win+P). You can change them in Settings
- **Own apps:** Files, Terminal, Settings, Text Editor, Photos, Music, Calendar, Clock, Weather, Calculator, Task Manager and Archive. Firefox, VLC and GParted are included
- **Apps from anywhere:** install a `.deb`, an AppImage or an archive from one window, with undo for updates
- **Backup:** your folders to a USB disk, with older versions, and an optional password (new, tried only with pretend disks)
- **Sign in:** password, PIN, or a fingerprint reader that Linux supports
- **Digital wellbeing:** time in each app, limits, focus and breaks
- **Updates:** NexusOS, Debian and Firefox from Settings > Update
- **Installer:** beside Windows or another Linux, on a whole disk, encrypted, or on partitions you choose

These are new, and were tried only with test servers, pretend devices and virtual screens:

- **Face unlock:** with an infrared camera. Not yet measured with real faces
- **Remote desktop:** connect to a Windows PC or another computer that offers RDP, or into this one
- **Network boost:** several connections share the downloads
- **Casting (Win+K):** the screen to a Chromecast, sound to Cast speakers, files to a DLNA television
- **HDR:** 10-bit colour, off until you turn it on in Settings > Display

[TODO.md](TODO.md) lists what works and what is still missing.

## Install

You need a 64-bit Intel or AMD processor, 2 GB of memory, 24 GB of disk and a 4 GB USB stick. UEFI with Secure Boot and older BIOS computers both work.

1. Download the ISO and its checksum from [Releases](https://github.com/Chandirasegaran/nexus-os/releases), then run `sha256sum -c` on the checksum file.
2. Write the ISO to a USB stick, for example with balenaEtcher or with Rufus in DD mode. This erases the stick.
3. In Windows, turn off Fast Startup and have your BitLocker recovery key at hand.
4. Start the computer from the stick, try the desktop, then open **Install NexusOS**.

How new versions will reach you, and how to undo one, is in [docs/upgrades.md](docs/upgrades.md).

## Build and test

You need Docker. Everything is built inside a Debian 13 container, so the programs match the target system.

```bash
tools/dev/run.sh cargo test --workspace
```

The first run builds the container, which takes a few minutes. [CLAUDE.md](CLAUDE.md) explains the code and its rules, and [the developer notes](.claude/skills/nexusos-dev/SKILL.md) how to run the desktop tests and build the ISO.

| Folder | What is in it |
|---|---|
| `crates/` | Window manager, shell, login, installer and shared libraries |
| `apps/` | One folder for each app |
| `config/`, `distro/` | System settings and packages of the installed OS |
| `assets/` | Icons, sounds, wallpapers and the boot theme |
| `tools/` | Build container, desktop tests, ISO build and its tests |
| `docs/` | Designs and decisions, starting with the [build plan](docs/PLAN.md) |

## Help build it

Start with [CONTRIBUTING.md](CONTRIBUTING.md). Issues marked [`help wanted`](https://github.com/Chandirasegaran/nexus-os/labels/help%20wanted) are a good place to begin. Testing on your own computer and telling what happened helps as much as code.

## Author

Made by **[Chandirasegaran](https://github.com/Chandirasegaran)**.

## License

The NexusOS code is under the [MIT license](LICENSE). Fonts, icons and other people's code keep their own licenses, listed in [THIRD_PARTY.md](THIRD_PARTY.md).
