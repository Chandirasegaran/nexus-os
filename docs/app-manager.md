# The app manager

`nexus-apps` is the user-facing window (**Installed**, **Updates**, **Store**,
and the modal sheet for an opened package or archive file). It always runs as
the signed-in user. `nexus-appd` is the small D-Bus system service that performs
privileged Debian package operations as `root`.

## Tests

`tools/dev/smoke/appd.sh`, `apps.sh`, `apps-jobs.sh` (the window with the real
service: progress, the queue, Cancel), `apps-icons.sh`, `apps-form.sh` (the
install form and Edit) and `apps-form-small.sh` (the same in a 640 by 480
window), `update-itself.sh` (what installs by itself), `restore.sh` (restore
points in Settings) (containers); `tools/dev/restore-fs.sh` (the restore engine
on ext4, xfs and btrfs images); `tools/iso/restore-test.sh` (a released system,
bad update, go back, in QEMU) and `restore-mini.sh` (a small Debian, quicker); `tools/iso/apps_test.py`
(an installed machine in QEMU: power cut, full disk, both ways of undo).

## Architecture

### `nexus-appd` (`crates/nexus-appd`)

- **Bus & activation:** owns `org.nexusos.Apps1` on the system D-Bus
  (`/org/nexusos/Apps1`), activated on demand by systemd (`nexus-appd.service`)
  and exits 60 seconds after its last request.
- **One job at a time:** the service refuses a second job, and a lock file
  (`/var/lib/nexus/apps/lock`) makes the boot units and root's command line
  wait too.
- **Polkit authorization:** every D-Bus method asks `org.freedesktop.PolicyKit1`
  (`CheckAuthorization` with interactive auth allowed) for the caller's action:
  - `org.nexusos.apps.look` (active desktop session): `Status`, `RepairSeen`,
    `Simulate`, `Refresh`, `Inspect(fd)`
  - `org.nexusos.apps.change` (admin authentication): `Run(job, without_undo)`
  - `org.nexusos.apps.undo` (admin authentication): `Undo`
- **Stopping:** asked to stop, the service takes no new job, finishes the
  running one and leaves; `repair` and `undo` catch the signal too. While a job
  runs a logind inhibitor holds off shutdown and sleep.
- **Exact names:** apt reads a name it does not know as a pattern, so a name to
  install must be a real package in its list and a name to remove or update an
  installed one, spelled exactly. A plan without removals runs with
  `--no-remove`.
- **A `.deb` is for who opened it:** the token starts with that user's id.
- **Fixed verbs & input validation:** `Job` is a closed enum (`Install`,
  `InstallDeb`, `Remove`, `Update`, `CleanUp`, and `Fixes`, which only the hourly
  job makes). Every package name is validated
  with `package_name` before becoming an argument after `--`, and external tools
  (`/usr/bin/apt-get`, `/usr/bin/dpkg`, `/usr/bin/dpkg-deb`,
  `/usr/bin/dpkg-query`, `/usr/bin/dpkg-repack`, `/usr/bin/apt-cache`,
  `/usr/bin/apt-mark`) are invoked directly with a cleared environment — never
  through a shell.
- **`.deb` staging by file descriptor:** `Inspect(fd)` takes an open file
  descriptor from the caller, copies up to `meta.len().min(4 GiB)` into a
  root-only directory (`/var/lib/nexus/apps/incoming/<uid>-<rand>.deb`), and
  inspects and installs from that root-owned copy (`InstallDeb(token)`).

### System protection & repair

- **Protected packages (`protect.rs`):** simulations that would remove
  `nexus*`, the last known-good kernel (`linux-image-<release>`), `grub*`,
  `shim*`, `initramfs-tools*`, `cryptsetup*`, login/session/network packages,
  dpkg `Essential`/`required` packages, or any package listed in
  `/usr/share/nexusos/protected-packages` (generated at image build time) are
  refused with an explanation naming the protected package.
- **Last good kernel:** `nexus-boot-good.service` runs `nexus-appd boot-good`
  after the login screen starts, recording the running kernel in
  `/var/lib/nexus/apps/good-kernel` and keeping it in
  `/etc/apt/apt.conf.d/55nexus-good-kernel` (`APT::NeverAutoRemove`).
- **Crash / power-cut recovery:** `nexus-appd` marks `/var/lib/nexus/apps/busy`
  while modifying packages. At boot (`nexus-appd-repair.service`) and when
  `nexus-appd` starts, `repair` runs `dpkg --configure -a` and (if safe against
  protected packages) `apt-get -f install`, then persists the outcome in
  `repaired` for the window to display.

### Undo & boot recovery

- Before `Update`, upgrading `InstallDeb` or what installs by itself (`Fixes`), `nexus-appd` checks free space on
  `/var/lib/nexus/apps`, repacks each package that will change or be removed
  using `dpkg-repack` into `/var/lib/nexus/apps/undo/<id>/debs/`, and atomically
  writes `manifest.json` last (keeping the last 2 complete snapshots).
- When space is tight, `plan.undo_room` is false and the window offers to free
  space or continue without an undo (`without_undo = true`).
- While a complete undo exists, `/boot/nexus-undo-available` is present so GRUB
  (`/etc/grub.d/11_nexus_undo`) displays **"Undo the last update"**, booting
  with `nexus.undo=1 systemd.unit=nexus-undo.target` (`nexus-undo.service` runs
  `nexus-appd undo --boot` on tty1 and reboots).
- An undo is simulated first and refused if it would take a part of the system
  that the update did not add. The running kernel is left in place.
- What installs by itself goes this way too (`Job::Fixes`, a job that cannot be
  sent over the bus), so it has an undo; without room for one it is not
  installed. The `unattended-upgrades` run is switched off. See
  [upgrades.md](upgrades.md#what-installs-by-itself).
- A new NexusOS version also gets a restore point of the whole system, made by
  `nexus-appd` before anything is installed (`restore-make`, `restore-go`,
  `restore-remove`; polkit `org.nexusos.apps.restore` for the last two; they take
  a number and nothing else). `docs/upgrades.md`, step 3.

### `nexus-apps` (`apps/nexus-apps`)

- **Three-layer separation:**
  - Logic (`model.rs`, `store.rs`, `system.rs`, `unpack.rs`, `user.rs`): no
    `iced` types, unit-tested.
  - State & bounded workers (`app.rs`, `actions.rs`, `worker.rs`): all disk,
    D-Bus and PNG/SVG icon decoding runs off the window thread with bounded
    queues and generation counters dropping stale results.
  - Views (`view.rs`, `view/{installed,updates,store,sheet,form}.rs`): uses `nexus-ui`
    and `nexus-app` tokens, spacing steps `{4, 8, 12, 16, 24, 32}`, keyboard
    navigation, and modal sheets.
- **AppImage & archives (`user.rs`, `unpack.rs`):** installed per-user in
  `$XDG_DATA_HOME/nexus-apps/<id>/` with desktop entry `nexus-app-<id>.desktop`.
  Archives are unpacked inside `bubblewrap` (`--unshare-all`, no network, 600 s
  timeout, 8 GiB / entry-count limits); `..`, absolute paths, escaping links,
  and devices fail the archive, and setuid/setgid bits are stripped. Source-only
  archives unpack to `~/Downloads/<name>-source` and open in Files. Uninstalling
  moves the app (and optionally listed data folders) to the Trash.
- **Store (`store.rs`):** reads Debian DEP-11 AppStream YAML from
  `/var/lib/swcatalog/yaml` (with cached icons) offline without tracking.
- **Desktop integration:** Start and taskbar right-click **Uninstall** invokes
  `nexus-apps --uninstall <id>`, and Files opens `.deb`, `.AppImage`, `.rpm`,
  and supported archives with `org.nexusos.Apps.desktop`.

## The form for an archive or AppImage

Opening one unpacks it, reads it and shows a form, confirmed once: the icon,
name, version, program, menu group and terminal command, all changeable; then
size, that it is for this person only, and what it replaces. **Edit** on the
Installed page (or F2) opens the same form for an installed one without
unpacking again. Nothing here installs for all users.

Tab goes through the icons, "Choose a picture", the fields, the groups, Cancel
and Install; arrows change the choice within a group; Enter installs, Escape
cancels. A wrong field says why beside it and Install stays off.

### What is read (`scan.rs`)

Files only, in this order, the first answer for each detail winning:
`product-info.json` (JetBrains, Android Studio), `application.ini` (Mozilla),
the program's `.desktop` entry, `resources/app/package.json` or the one inside
`resources/app.asar` (Electron), AppStream files, a version file. After the
files comes the version in the file's name. Only when there is none is the
program run with `--version`, inside `bubblewrap` (no network, home or
display, 5 s); without `bubblewrap` it is not run, and an AppImage is never run
for it.

Pictures: the one a file above names, the menu entry's `Icon=`, `.DirIcon`,
`share/icons`, `pixmaps`, then pictures named like the app, `icon` or `logo`,
also inside `app.asar`; PNG, SVG and ICO (ICNS is not read). Up to six are
offered. With none the letter tile is shown, and the form says so.

All of it is untrusted: texts lose control and direction characters and are cut
at 80, pictures are decoded with size limits (SVG that refers to other files is
refused), an asar header is limited to 8 MB and its paths are only compared,
never opened, and nothing is followed out of the package.

### What is written

The chosen picture is copied to `files/.nexus-icon.png` or `.svg`; the ones to
choose from stay in `files/.nexus-pick/`. The terminal command is a small
script in `~/.local/bin` (on the session's `PATH`, `nexus-session/src/env.rs`)
with a line `# Made by NexusOS Apps: <id>`. A name is letters, digits, `.`, `_`
and `-`, at most 40, not starting with `-` or `.`; a name already on `PATH`, or
a file without our line, is never taken. Uninstall moves the command to the
Trash with the app. An upgrade keeps name, group, command, program and a
picture the person chose.

## Windows of programs installed from a file

The window manager gives the windows of such a program the id of its menu
entry, `nexus-app-<id>`, by the path of the process
(`nexus_launcher::installed_by_apps`), so name, icon and pinning are right even
when the program calls itself something else. `StartupWMClass` is written when
the package's own files say it.

Programs installed before are looked at again once, at sign-in
(`nexus-apps --repair`, an autostart entry) and when Apps opens
(`Record::looked`); that repair does not read inside `app.asar`.

## The line of jobs

Every install, update, removal, clean-up, undo and look for updates joins one
queue (`jobs.rs`), worked through one at a time (`worker_jobs.rs`). The sheet
becomes the job's progress the moment it is confirmed; closing it, or the
window, stops nothing. The process stays without a window until the queue is
empty (`keep_alive`), says how each unwatched job ended with a notification and
then leaves. Opening Apps again shows the queue as it is.

A second job says "Waiting for ...", and so does one that finds the service
taken by Settings or the boot units (asked with `Status`, which needs no
password). While the service is busy a `.deb` is read as the signed-in user
(`model::peek_deb`). At its turn the file is handed over again and must still
be the package and version that were confirmed, and may remove nothing that was
not said.

"Cancel" is there while a job waits. If the program is killed (sign-out), the
service finishes the job it has; the queue is lost.

## Progress and Cancel

`nexus-appd` sends a percent and a stage, never apt's or a package's words:
`wait` (apt's locks are taken by another program), `download <bytes>`,
`keep` (packing the old versions), `install`, `remove`, `finish`. The window
shows a number where there is one and a moving bar where there is none, in the
sheet, at the top of every page and on the app's row. The task bar has no way to
show progress, so Apps shows none there.

What has to be fetched is downloaded first with `apt-get -d`, which changes
nothing. `Cancel` (bus method `Cancel`, polkit `look`, only for the user whose
job it is) kills that download or ends the wait for apt's locks. After that the
job is closed to it (`Stop`), before the first package is touched.
