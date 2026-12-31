---
name: nexusos-dev
description: Build, test, debug and release NexusOS, the Rust desktop on Debian in this repository. Use for any work here - running the checks, taking screenshots of the desktop, adding or changing an app or a system package, building the ISO, testing an install in QEMU, or preparing a release.
---

# Working on NexusOS

Read `CLAUDE.md` first for the rules and the map, and `CONTRIBUTING.md` for how a change gets in. All paths are from the root of the repository.

## Set up once

You need Docker, and QEMU with KVM for the ISO tests. Nothing is installed on the host.

```bash
docker build -t nexusos-dev tools/dev
docker build -t nexusos-unlock-test -f tools/ci/test.Dockerfile tools/ci
```

`nexusos-dev` compiles. `nexusos-unlock-test` adds what the desktop tests need, and `build-bins.sh` uses it too. Build output lives in the Docker volume `nexusos-target`; give each worktree its own with `NEXUS_TARGET_VOLUME=nexusos-target-<name>`, or two builds spoil each other. One cache takes 6 to 20 GB: check `df -h` before a big build.

`tools/dev/run.sh` always uses the image `nexusos-dev`. For the full desktop tests run the other image the same way:

```bash
docker run --rm --init --memory 6g --cpus 8 -v "$PWD:/src" -w /src \
  -v nexusos-target:/target -v nexusos-registry:/opt/cargo/registry \
  -e CARGO_TARGET_DIR=/target nexusos-unlock-test bash tools/dev/smoke.sh files settings
```

## Check a change

From quick to complete:

1. `tools/dev/run.sh cargo clippy --release -p nexus-files --all-targets -- -D warnings`
2. `tools/dev/run.sh cargo test --release -p nexus-files`
3. `tools/dev/smoke.sh <scenario>` in the test image. Each file in `tools/dev/smoke/` is one scenario: it starts the real window manager on a virtual screen and uses it.
4. Everything: clippy and tests with `--workspace`, `tools/dev/check-native.sh`, then `smoke.sh` without names.

Then **look at the pictures** in `.scratch/smoke/<scenario>/*.png`. A test can pass while the window looks wrong.

- `SMOKE_CRATES="nexus-calc" tools/dev/smoke.sh calc` builds only the desktop and that app.
- `SMOKE_JOBS=6` limits how many scenarios run at once. With too many, pictures come late and tests fail for no real reason.
- A failure on a busy PC proves nothing: run that scenario again alone before you call it a fault, or before you call it harmless. Never run the same scenario twice at once from one worktree, since both use one folder.
- A line `NOTE` says that a stand-in took the place of a real program, such as bubblewrap.
- A line `SKIP` means the image lacks a program, so that part was **not** tested. `remote-client` needs `xrdp`, and `tray-real` needs VLC and Nextcloud; the head of each script says what.
- Do not edit files while a check reads the same worktree.

### The check on GitHub

Pushing a branch `ci/<name>` runs the check on GitHub's machines (`.github/workflows/check.yml`): `code` is clippy and unit tests, `desktop` is every scenario. Pushing any other branch runs nothing. Outside contributors run it in their own fork.

- **Never push to a branch whose run you still want:** the new run cancels the old one.
- **Quick run:** a file `.ci-quick` in the root, crates on its first line and scenarios on its second. Only those crates plus the window manager, shell, `nexus-ipc` and `nexus-portal` are built. A scenario that needs another program, such as `nexus-forecast` for `weather`, then fails or skips for that reason alone: name every program it starts.
- `.ci-quick` and other changes for the test only stay on the `ci/` branch. They never go into the pull request.
- **Read the result, not the colour.** The log shows only lines that begin with `FAIL`, `SKIP` or `ALL`. What failed runs once more by itself; passed then is fine, failed twice is not.
- **`SKIP` is not a pass.** Look that the scenario of your change really ran. A missing program goes into `tools/ci/test.Dockerfile`, on lines of its own so that two branches merge.
- The whole run takes about an hour. When it ends at the time limit of `check.yml`, raise the limit on the `ci/` branch.

### When a test fails that your change does not touch

Do not wave it away, and do not raise a limit until it passes. Find out why first: run it on `main`, read what it measures, look at its picture. Causes seen so far: a limit without room (20 pictures a second, 40 allowed in "two seconds"), a position that depends on the width of today's date, accounts another test left behind, a thread that has ended but is still listed for a moment. Then make the test steady in a commit of its own, and show that it still catches the real fault.

### Checks outside the desktop tests

Each needs root in a container that is thrown away; the head of the script says how to start it.

| Script | Run it after a change to |
|---|---|
| `tools/dev/boost-netns.sh`, `boost-three.sh` | network boost: two unequal lines, or three of 10 Mbit/s, on a real kernel |
| `tools/dev/get-netns.sh` | `nexus-get`: one file over two unequal lines, one pulled or silent in the middle |
| `tools/dev/ntfs-order.sh` | `nexus-write-order` or making Windows smaller: a power cut at every write |
| `tools/dev/rdp-remoted.sh` | remote desktop, with its root helper |
| `tools/models/test.sh` | the models of face unlock |
| `tools/deb/release-test.sh` | `tools/release.sh`: sends nothing anywhere |

## Write a scenario

Start with `source "$(dirname "$0")/lib.sh"`. It gives a private display, bus, home folder and window manager, and the helpers `wait_for`, `pass` and `fail`. Wait for a line or a state, never for a fixed time. A scenario that replaces a system program, such as `ip`, must pass on what it does not fake, because others run beside it in the same container. Put `# accounts` on a line of its own when the scenario changes users or passwords, so that it runs alone. Remove the accounts and files it made in its `EXIT` trap: the login screen of the next scenario lists every account there is. Never fill a real disk, `/dev/shm` or the memory of the machine: use a small file system or a written `/proc` file. Copy the style of a small one, such as `snap.sh`.

## Add an app

A new app is dead on the ISO when one of these is missed:

1. `apps/nexus-<name>/`, and its line in `members` of `Cargo.toml`. Build the window on `nexus-app` and `nexus-ui`; look at `apps/nexus-calc` for a small example
2. Icon in light and dark: `assets/icons/apps` and `assets/icons/apps-dark`, and `crates/shell-core/src/icons.rs`
3. Desktop file in `apps/nexus-<name>/data/`, put in place by `tools/deb/stage.sh`, with the file types it opens
4. Its programs in the list of `tools/iso/build-bins.sh`
5. The build line and a scenario in `tools/dev/smoke.sh` and `tools/dev/smoke/`
6. `docs/<name>.md`, and its line in `TODO.md`

The same goes for a background service: point 4 is the one that gets forgotten. Debian packages go into `distro/packages.list`. Prefer a good existing program over writing our own; GParted, VLC and Disk Usage Analyzer are bundled for that reason.

## Change something that runs as root

1. Read its document, and write down who may ask for what.
2. Take numbers and fixed words from the caller, never paths, names or addresses. Check with polkit like the neighbours.
3. Test the refusals first: another user, the wrong password, a reused process number, a link instead of a file, a cut at every step.
4. Files people may have changed under `/etc` are written new and renamed, twice gives the same result, and an owner's own text is left alone.
5. Secrets go through standard input or an open file, never in an argument, the environment, a log or a file on a disk.
6. Say in the pull request that a person should read this part, and which files.

## Build the ISO

```bash
export NEXUS_FACE_MODELS=../build/face-models   # or: fetch
tools/iso/build-bins.sh ../build/bins
tools/deb/build.sh --bins ../build/bins --out ../build/out
tools/iso/build-desktop.sh --bins ../build/bins --deb ../build/out/nexusos-VERSION.deb --out ../build/iso
```

- The version comes from `Cargo.toml`. `docs/releases/VERSION.md` is packed too, so finish the notes before the package.
- `NEXUS_FIREFOX_ADDON=/path/signed.xpi` gives Firefox our download add-on. Without it nothing of the add-on is installed (`docs/downloads.md`).
- Without `NEXUS_FACE_MODELS` the build works, but face unlock is not shown. `tools/models/face.sh` checks size and checksum of both models.

It takes no root and no `--privileged`. The file must stay under 2 GB, the limit of a GitHub release. `NEXUS_CPUS` limits the processors, and `NEXUS_ISO_VOLUME` keeps two builds apart.

## Test the ISO

```bash
tools/iso/test-desktop.sh 2d ../build/iso/nexusos-VERSION-amd64.iso ../build/vm/desktop
NEXUS_KEEP=1 NEXUS_ISO=../build/iso/nexusos-VERSION-amd64.iso tools/iso/test-install.sh uefi
python3 -B tools/iso/login_test.py installed
```

- `test-install.sh all` has every way to install: beside Windows, encrypted, by hand, power cut in the middle. Run it after any change to `apps/nexus-installer`.
- `login_test.py` uses the disk that `NEXUS_KEEP=1` kept, with the same `NEXUS_VM_DIR` and `NEXUS_ISO`. Modes: `live installed accounts monitors pin sleep soak extras remote`. `remote` connects with FreeRDP (`NEXUS_RDP` says how to start it). `soak` is long use, and watches memory and crashes.
- **Long use** (hours; sleep, little memory, a full disk): `python3 -B tools/iso/long_test.py ISO OUT --hours 5.5`. Needs KVM and OVMF, no container; it installs the ISO onto an image in `OUT.work` itself. `OUT/result.txt` has the verdict, `samples.csv` memory, open files and threads over time. `--hours 0.25` tries the steps but is too short to judge growth; `--selftest` checks the judgement only; tesseract on the host, if there, reads the notices.
- Give one virtual machine 2 to 3 GB, and run at most two; `NEXUS_VM_MOST=4` with `test-install.sh -j 4 all` allows more on a PC with 30 GB of memory. Test disks take 5 GB each; delete them afterwards.

## Find a fault

- **Nothing on the screen:** each program writes to the journal under its own name, such as `journalctl -b -t nexus-comp`; for login, `journalctl -b -u greetd`. In a scenario, `comp*.log` beside the pictures.
- **Works in the scenario, dead on the ISO:** the program is not in `build-bins.sh`, its package is not in `packages.list`, or its service or permission is not in `tools/deb/stage.sh` or `postinst`.
- **`--locked` fails after a merge:** do not take a fresh lock file. Keep ours, then let `cargo metadata --offline` add only the missing packages, and look at the difference.
- **More memory than before:** `check-native.sh` first, since features are shared by everything built in one run. Then `tools/dev/soak.sh`.
- **Pictures drawn while idle:** the window manager logs `frames/s`. It must fall to 0.

## Release

1. Full check green, on the exact commit that is built.
2. ISO built from that commit. Three starts, an install, sign-in and `extras` pass on **that** file. A rebuilt ISO is a new file and needs its tests again.
3. Security: `cargo audit`, and a read of every change that runs as root, handles passwords, writes disks or listens on the network.
4. `sha256sum` file, and notes that say what is new **and** what was never tried, such as real hardware.
5. Join into `main`, then `tools/release.sh VERSION DIR`. It signs, and publishes the package and the ISO; 10 % of the computers get it first. The owner types the password of the key; never ask for it or store it.
6. `tools/release.sh promote 50`, then `100`, when nobody reports a fault. `stop` holds it back.

To try a package on a real PC before that: `tools/release.sh test VERSION DIR`, with a version like 0.1.1.1. Only computers on the channel Test get it. `docs/upgrades.md` tells how updates work.

Publishing, tagging and deleting a branch need the owner's yes.
