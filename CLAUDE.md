# NexusOS

A desktop operating system on Debian 13: our own window manager, shell, login, apps and installer, all in Rust. People use it as their daily computer, so stable and light come first.

This file is for everybody who works here, person or AI agent. How a change gets from an idea to `main` is in `CONTRIBUTING.md`. For building, testing, adding an app, making the ISO or releasing, use the skill `nexusos-dev` (`.claude/skills/nexusos-dev/SKILL.md`).

## Read first

- `docs/PLAN.md`: every decision, with its reason, and the resource limits
- `TODO.md`: what is done, what is open. What to do next is in the GitHub issues, with a priority and a status
- `docs/README.md`: which document is about what
- `docs/<part>.md`: how a part works, such as `files.md`, `installer.md`, `login-lock.md`, `system-helper.md`. Read it before you change that part, and change it together with the code
- `prototypes/desktop/`: how the desktop should look and behave. A drawing only, nothing of it ships

## Rules that never bend

- **The person's work comes first.** NexusOS never closes a program by itself, and never deletes, moves or overwrites a person's files: not when memory runs out, not when the disk is full, not from Trash or Downloads. It warns early and lets the person decide. A program is closed the normal way, so that it can ask to save. What removes something says what, and asks first.
- **Never lock anybody out.** The password always works. A fault in PIN, face, fingerprint or keyring never stops a sign-in, and never lets the wrong one in.
- **Native only.** No web view, Electron, HTML or JavaScript in any interface. `tools/dev/check-native.sh` checks it.
- **The shell draws on the CPU.** `iced_wgpu` or `wgpu` must not reach `nexus-shell`; it grew from 13 to 138 MB once.
- **Stay inside the limits** in `docs/PLAN.md` ("Native only"): memory, time to open, and no pictures drawn while nothing changes.
- **Build and test in containers and virtual machines.** Never touch a real disk, boot entry or the host's settings. Installer tests use image files.
- **The hardware clock stays in local time**, because of Windows beside us.
- **No dead switches.** A feature that does not work yet is not shown, and what is untested is said so in its document.
- **No secrets in the repository.** It is public: no keys, passwords, names of people's machines or private addresses.
- **Vendored crates** in `crates/vendor` carry our patches. Never run a plain `cargo update`; change one package at a time and build with `--locked`.

## Where things are

| Path | What |
|---|---|
| `crates/nexus-comp` | Window manager (Smithay): windows, screens, input, shortcuts. Starts and trusts the shell, lock and password window |
| `crates/nexus-shell` | Bars, Start, search, notifications, quick settings, on-screen keyboard |
| `crates/nexus-ipc` | Private socket between window manager and shell |
| `crates/nexus-ui`, `nexus-app`, `nexus-motion` | Theme and controls; what every app window needs; animation maths |
| `crates/shell-core`, `nexus-launcher` | Shared basics: icons, app list, helpers |
| `crates/nexus-config` | Settings file shared by all |
| `crates/nexus-system` | Live data and actions: network, sound, screens, battery; the root helper `org.nexusos.System1` |
| `crates/nexus-greeter`, `-lock`, `-ask`, `-auth`, `-authd`, `-pam-pin` | Login, lock, password window, PIN |
| `crates/nexus-faced`, `-pam-face` | Face unlock: the service that sees the camera, and the PAM module that only hears yes or no |
| `crates/nexus-remoted` | Remote desktop into this PC (RDP), started by the window manager only while it is on |
| `crates/nexus-castd` | Casting to screens and speakers, started on demand |
| `crates/nexus-portal` | File chooser, screen sharing, screenshots, permission questions for other programs |
| `crates/nexus-splash`, `nexus-session` | Boot and shutdown screen; starts and watches the desktop |
| `crates/nexus-appd`, `nexus-admin` | Installs packages as root; writes one file as root |
| `crates/nexus-update`, `-drivers`, `-tray` | Update notices, drivers for this PC, programs that run without a window |
| `crates/nexus-write-order` | Loaded into `ntfsresize` only: moved Windows data is stored before the records that point to it |
| `crates/nexus-fs`, `-print`, `-agenda`, `-forecast`, `-exchange` | File work, printing, calendar data, weather data, clipboard |
| `apps/` | One folder for each app. `nexus-installer` is the disk engine (JSON, root); `nexus-setup` is its window |
| `distro/` | Package list, files and hook that turn Debian into NexusOS |
| `config/`, `assets/` | Login and security settings; icons, sounds, wallpapers, boot theme |
| `tools/dev/`, `tools/iso/`, `tools/ci/` | Containers and desktop tests; ISO and QEMU tests; GitHub check |

`nexus-notifications` holds the rules of the notification list, used by the shell. `nexus-taskbar`, `nexus-control-center` and `nexus-accessories` are leftovers of the first version. Nothing uses them; do not build on them.

## Code that needs extra care

Read `docs/login-lock.md` or `docs/installer.md` first, keep changes small, and test the refusals as well as the good path:

- anything that writes to a disk (`apps/nexus-installer`, `crates/nexus-write-order`)
- anything that runs as root (`nexus-appd`, `nexus-admin`, `nexus-authd`, the system helper with network boost)
- anything that listens on the network (`nexus-remoted`): read `docs/remote-desktop.md`
- anything that handles a password, PIN, fingerprint or face: never log it, and clear it from memory
- the lock screen: when it crashes, the screen must stay locked

Do not reformat whole files in `nexus-auth`, `nexus-greeter` or `nexus-lock`.

## Habits

- `main` is the only long-lived branch. Work on a branch `wip/<topic>`, one topic each, and open a pull request when the full check is green. The owner merges.
- Say what is true. "Tested" names the test and where it ran; "not tested" is a part of every pull request and document. A skipped test is not a passed one, and nothing is called safe or faster without a measurement.
- Change a document in the same pull request as the code it describes.
- Commit named files, not `git add -A`: tests and vendored crates leave files behind.
- Messages say what a person notices: `fix(files): keep the scroll position after a rename`.
- Clippy runs with warnings as errors. A bug fix comes with a test that failed before.
- Pictures tell more than logs for this project: look at the screenshots of a test before you call an interface done.
- Text in the interface is plain and short, in sentence case, and says what happens.
