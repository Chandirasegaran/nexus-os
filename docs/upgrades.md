# Updating and upgrading NexusOS

Plan of 25 December 2026. Built since: step 1 as one package with our signed
source, and the Update page. Not built: steps 2 to 4 and "Repair or upgrade".

## Today

- Nothing installs by itself unless "Install updates by themselves" is on
  ([below](#what-installs-by-itself)).
- The app manager updates packages, keeps an undo of the last update and puts
  "Undo the last update" in the boot menu when there is one.
- NexusOS itself comes as the package `nexusos` from our signed source, since
  0.1.1. Only 0.1.0 has no source and is updated once by hand.

## Three kinds of change

| Kind | Example | How often | Restart |
|---|---|---|---|
| Fix | 0.1.0 to 0.1.1, a security fix | When needed | Sign out, or none |
| New version | 0.1 to 0.2, new features | Every 2 to 3 months | One |
| New base | Debian 13 to Debian 14 | Every 2 years or so | Two, about 20 minutes |

All three come from Settings > Update, with the same look: what is new, how
large, how long, "Update tonight" or "Update now". Nothing restarts by itself.

## Step 1: packages and a signed source

- Packages: `nexus-desktop` (window manager, shell, session, lock, greeter),
  one for each app, `nexus-system` (root helpers, policies, boot files),
  `nexus-archive-keyring`, and `nexusos`, which depends on exact versions of all
  so that parts of two releases never mix.
- Files that were on the first image without a package are taken over: dpkg
  replaces a file nobody owns. Settings people changed under `/etc` are kept.
- Source: an ordinary apt repository of static files, `stable` and `test`
  channels. `Signed-By` names our key, and a pin lets only our own package names
  in from it, as with Mozilla's.
- Keys: the signing key stays off the build machines and off GitHub. A second
  spare key ships in the keyring from day one, so a lost or stolen key can be
  replaced by a normal update. The index expires after 30 days, so an old copy
  cannot be passed off as current.
- A release goes to `test` first, and to `stable` after a week without a
  serious fault.

## Step 2: new versions, installed on restart

Replacing the desktop under a running session is where updates break. So:

1. Download in the background while the person works, on battery or metered
   networks only when asked.
2. Check first: free space, signatures, power, and a dry run. A plan that would
   remove the desktop is refused.
3. On restart the system starts into a small update mode (systemd's
   `system-update.target`), shows progress in the splash's look, installs,
   restarts.
4. The first start proves itself: login screen up, window manager alive,
   network service running. `nexus-boot-good` already marks a good start. After
   two failed starts the boot menu waits with "Go back" already chosen (step 3).
   It does not go back by itself.

A power cut is safe at each step: before the switch the old system starts, and
after it the installation is finished at the next start, as the app manager
does today.

## Step 3: a restore point for the whole system

Undo of single packages is not enough for a new version. Before the installed
`nexusos` package changes to another version, small fixes included,
`nexus-appd` makes a restore point; **Make a restore point** in Settings >
Update makes one at any time. Too little room is said before anything is
downloaded or changed, with "Update without undo" as a choice of its own. A
point made for an update that then stops before changing anything is removed
again. Other updates (Debian, a new kernel on its own) make no point. Code: `crates/nexus-restore` (the engine),
`crates/nexus-appd/src/restore.rs`.

### What a restore point holds

`/usr`, `/etc`, `/var/lib/dpkg`, `/var/lib/nexusos`,
`/var/lib/apt/extended_states`, and the running kernel with its start-up file
(copies in `/boot/nexus-restore/<id>/`). The rest is in
`/var/lib/nexus/restore/<id>/`, on the same file system, readable by root only,
its manifest written last, and only then does it appear in the boot menu.

`/usr` shares space with the running system: reflinks on btrfs and xfs where
they work, else hard links. Hard links are used only for files dpkg installed,
which it replaces by rename. Set-id and sticky files are copied (dpkg takes
their rights away before it removes them), and so is what no package owns.
`/etc` and the package lists are always real copies. A checksum of every file is
recorded and checked before going back. A system file that was changed in place
makes the point unusable; it is never mixed into a half-old system.

No restore point, with the reason said, when one of these folders is on another
file system or has something mounted below it, when `/bin`, `/sbin` or `/lib` is
not a link into `/usr`, or when the computer does not start with GRUB. The page
then shows no restore points at all.

ext4 is what the installer makes. The engine's own tests also run on xfs and
btrfs, but no computer or virtual machine has gone back on either. Another file
system is refused if it cannot exchange two folders.

### Going back

"Go back to NexusOS 0.1.1 (29 December)" in the boot menu, or **Go back** in
Settings (which asks, then restarts). The work is done by
`/usr/libexec/nexus-restore` from the start-up file, after an encrypted disk was
unlocked and before the system is in use. The boot menu entry starts the kept
kernel, so it works when the new one does not. The Secure Boot signature of that
kernel is Debian's own, unchanged. A `/boot` of its own, as with encryption, is
mounted from `/etc/fstab` for this.

Started from the normal entry (**Go back** in Settings does that), the newest
kernel runs, which the older system may never have had. Its modules are then
lent to the older system for that one start: without them `/boot/efi` does not
mount. That start puts `/boot` right and restarts by itself with the old kernel.

Each folder is exchanged with the kept one by a single rename that cannot be
half done, in this order: `/usr/local`, `/usr`, `/etc`, dpkg, our package
state, apt's list. The plan is on the disk before the first exchange and counts
each step, so after a power cut the next start, whichever entry is chosen,
finishes it. A new NexusOS whose package no longer had the start-up script would
break this for the normal entry; the "Go back" entry has its own start-up file.
The system that was replaced is kept in the point: **Go forward**
brings it back until the point is removed.

### What does not go back

- Home folders, `/usr/local`, `/opt`, `/srv` and all of `/var` not named above.
- In `/etc`, as they are now: accounts, groups and passwords (`passwd`,
  `shadow`, `group`, `gshadow`, `subuid`, `subgid`), `sudoers` and `sudoers.d`,
  `hostname`, `hosts`, `machine-id`, `fstab`, `crypttab`, `adjtime`, the GRUB
  settings, time zone, locale and keyboard, `/etc/nexus`, saved networks and
  WireGuard, printers, SSH host keys, apt's sources and keys. The list with its
  reasons is in `crates/nexus-restore/src/keep.rs`.

Apps installed after the point are gone until going forward. Files that a person
put by hand in `/usr` or `/etc` since then move to the kept system, and are
deleted only when the point is removed.

Data under `/var/lib` stays as the newer programs left it. A service that wrote
a newer format may not read it after going back (NetworkManager, Bluetooth,
systemd, AccountsService, CUPS, fprintd, our face and PIN data, Flatpak). None
of these was tried across two real versions.

### After going back

The first start writes the boot menu again, holds the version one came from (it
does not install by itself; "Tonight" and "Update now" still install it),
takes newer points out of the menu until one goes forward, and says "You are back on NexusOS 0.1.1. Your
files were not changed."

### Room

At most two points are kept. None is removed without a press of **Remove**
(one that was never finished is cleared). After two weeks, or when room is
short, removing is suggested. While two are kept, a new NexusOS does not install
by itself and the page says why; fixes of Debian and Firefox still do. Pressing
"Update now" offers to remove the older point, naming it.

### Limits and what was not tested

- The boot menu chooses "Go back" after two bad starts only where GRUB can write
  its state: `/boot` on ext2, ext3 or ext4.
- Checking and recording take time on slow disks; the first start after going
  back waits for it before the login screen.
- "Two bad starts" means two starts that never got 60 seconds past the start of
  the login service. A login screen that is broken but whose service runs counts
  as good: choose "Go back" in the menu by hand.
- The boot menu asks for no password. Anybody at the computer can go back, and
  with it to older programs without their security fixes.
- A power cut while the first start after going back moves the kernel files can
  leave the menu's default pointing at a removed kernel, when the kernel had
  changed. The menu then has to be used to pick another entry, once.
- Of the kernels, only the one that ran when the point was made is kept. An
  older one that the new system removed is not put back.
- Programs installed into `/opt` or with data under `/var` can disagree with the
  package list after going back.
- **Tested:** the engine on ext4, xfs and btrfs images with a power cut after
  every step (`tools/dev/restore-fs.sh`); the page against stand-ins
  (`tools/dev/smoke/restore.sh`).
- **Written, not yet run:** `tools/iso/restore-test.sh ISO` installs a released
  NexusOS, puts a broken next version on it and goes back, with power cuts,
  also encrypted and with a newer kernel. Until it has passed, going back is not
  tested on a whole NexusOS. `tools/iso/restore-mini.sh` does a smaller round on
  a bare system; it has not finished a run either since the changes above.
- **Not tested:** a real computer, Secure Boot, `/var/lib` data across two real
  versions.
## Step 4: a new Debian base

Debian supports going up one version at a time, so NexusOS does too.

1. We build and test the new base for months in the `test` channel.
2. The Update page checks this computer: space, other sources, packages that
   no longer exist. Sources we do not know are switched off for the upgrade and
   listed afterwards.
3. Everything is downloaded before anything changes.
4. Restore point, update mode, install, prove itself.
5. The old base gets security fixes for at least a year after the new one, so
   nobody has to hurry.

The boot files need extra care beside other systems: the entries of Windows and
Pop!_OS and their order stay as they are, checked by the same tests as the
installer.

## Without internet, or when all else fails

The installer gets "Repair or upgrade": it finds a NexusOS, keeps home folders,
accounts, Wi-Fi and the list of apps, and puts the new system in place. Today
the manual page of the installer can already keep a home partition.

## Tests that decide

Each release upgrades from every version still supported, in a virtual machine:
normal, encrypted, Secure Boot, beside two other systems, btrfs, full disk,
power cut at each step, wrong signature, old index, going back, going forward
again. A release that fails one is not published.

## Order

1. Packages, signed source, keyring: **with or right after the first test
   release**, because a release without the keyring cannot be updated later
   except by hand.
2. Update page and update mode, used first for 0.1 to 0.2.
3. Restore point and return by itself.
4. "Repair or upgrade" in the installer.
5. The Debian 14 channel, once Debian freezes it.

## Built so far (25 December)

One package, `nexusos`, holds all of our own files (`tools/deb/`), and the ISO
installs that same package. Installing it by hand over an installed 0.1.0 was
tried in a virtual machine: it starts, signs in, keeps changed settings. Since
0.1.1 the signed source, its two keys (`distro/keys`), the channels and the
slow start are in use. Not built: the split into several packages.

## Releases, from 0.1.1

Decided after the first real computers ran 0.1.0.

| | What | When |
|---|---|---|
| 0.1.x | Fixes only, and small additions people miss at once | When a group of fixes is tested, about weekly at first |
| 0.2, 0.3 | New features | Every 2 to 3 months |
| 1.0 | Three months of daily use on several computers without a serious fault | When that is true |

- `main` always builds and passes the full check. A release is a tag on it.
- Each release has a list of what changed, a new ISO on GitHub, and packages in
  the `test` channel. They move to `stable` after a week without a serious fault.
- A serious fault (does not start, loses data, no sign-in, security) gets its own
  release at once, with only that fix.
- The programs show their version in Settings > About, and a problem report asks for it.

**From 0.1.0 to 0.1.1 by hand, once.** 0.1.0 has no source to ask. 0.1.1 ships as
one file, `nexusos-0.1.1.deb`, on the release page: open it, or
`sudo apt install ./nexusos-0.1.1.deb`. Once the key and the source exist it brings
them too, so that later versions arrive like Debian's own updates; until then
each one is installed by hand.
Files, accounts and settings stay as they are.

Before a release the update is tried on a virtual disk with the 0.1.0 that people
have, installed by its own installer.

## One way for every computer

Every NexusOS, on any hardware, asks the same source and gets the same packages.
Nothing is made for one machine, and no list of users or computers is kept: the
computer asks, the server never pushes.

| Part | Choice | Why |
|---|---|---|
| Index (small, signed) | On our server, `/apt`, with a copy on GitHub as second mirror (`mirror+file:` list in the package) | If one is down, the other answers |
| Packages (large) | Files of the GitHub release; the server redirects to them | Free and fast for any number of people |
| Trust | Our signature on the index, checked by apt. Never the address | A lost domain or a broken-into server cannot install anything |
| Slow start | `Phased-Update-Percentage`: 10 %, then 50 %, then all over three days; `test` gets it at once | A bad release is stopped before it reaches everybody |
| Bad release | Set to 0 %, and a fixed one with a higher number follows | People who have it are repaired the same way |

People with 0.1.0 have no source to ask, so they open `nexusos-0.1.1.deb` once,
or install from the 0.1.1 ISO. The release page says so at the top.

## Settings > Update

Its own entry in the sidebar, like Windows Update. The Apps window keeps its list
for apps and links here.

- **On top:** one state in large type: "You're up to date", "Updates available",
  "Downloading 40 %", "Restart to finish", or what went wrong in plain words with
  "Try again". Below it when it last checked, and **Check for updates**.
- **System upgrade card**, only when a new NexusOS is there: version, what is
  new (from the release list), size, "Install now", "Tonight". For a new Debian
  base it is a separate, calmer card with "Check this computer first".
- **Other updates:** Debian, Firefox, drivers and firmware (fwupd), folded, with
  versions and sizes.
- **Options:** install updates by themselves (off), ask before a new version
  (on), pause for 1 to 4 weeks (holds back security fixes too), do not use
  metered networks (on), times when I use the computer, channel "Stable" or
  "Test".
- **History:** what was installed when, and "Undo the last update".
- **Elsewhere:** one quiet notice, a dot on the Settings icon, and "Update and
  restart" / "Update and shut down" in the power menu while one waits. Nothing
  ever restarts by itself.

The page runs as the person. Everything that needs root goes through the existing
`nexus-appd` with its checks: it takes no package names, paths or addresses from
the page, only "check", "download", "install the offered set", "undo".

## What installs by itself

One switch, **Install updates by themselves**, off on a new installation. Off
means off: NexusOS, Debian's security fixes, the kernel from backports, Firefox
and drivers all wait for a button. Package lists are still fetched, and waiting
updates are still told.

**Who has it already.** Until 0.1.2 fixes installed by themselves. The
package's `postinst` looks once, on an upgrade: whoever never chose gets the
switch written down as on, so that no security fix silently stops; a choice made
before is kept, also `Unattended-Upgrade "0"` set by hand in
`20auto-upgrades`. A new installation writes nothing and so has it off.

**What "on" covers.** NexusOS fixes (a new version only with "Ask before a new
version" off), Debian's security archive, Debian backports (our kernel and
firmware) and Mozilla (Firefox). Which archive a version is from is what
`apt-cache policy` says, never the package's name (`update/origin.rs`).
Ordinary Debian updates wait, and so does a fix that needs one of them, would
remove a package, or is of a held package. A newer ordinary version does not
hide a security fix: the fix's own version is installed.

**One road, with an undo.** The hourly job (`nexus-appd tonight`) installs it
all with the same code as the Update button: the old packages are kept first,
apt's history lists it, and "Undo the last update" in Settings and the boot menu
takes it back. The last two undos are kept, and the downloaded packages are
removed afterwards. The `unattended-upgrades` run is switched off
(`apt.conf.d/61nexus-updates`); its list of origins and blacklist are not read.

- Only outside the hours of use, not below 40 % battery, not on a metered
  network unless allowed, not while another program has apt, and never a
  restart or a question about a setting (yours is kept).
- Without room for an undo nothing is installed; a notice and the page say why.
- What was undone does not come back by itself. A newer version does.
- While it installs, a logind inhibitor holds off shutdown and sleep, and
  stopping the unit waits for dpkg. A power cut is repaired at the next start.

## A release is one command

`tools/release.sh VERSION DIR` publishes the tested package and ISO of `DIR`:

1. It looks at everything first: on `main`, committed and pushed, the same version
   in `Cargo.toml`, package, ISO and notes, a higher number than the last one, and
   a server list that is the one this computer remembers. A refusal sends nothing.
2. It asks for the key's password and signs the list and the checksums, then checks
   the signature with the public keys that ship.
3. It uploads to a draft release on GitHub, compares the sizes, publishes it, and
   fetches the package back to compare it.
4. Last, the list on the server is switched over in one step (a link to a new
   folder; the last three stay), then its copy in the GitHub releases `apt-index`
   and `apt-index-test`.

GitHub can build the ISO: pushing a branch `iso/VERSION` builds the programs and
the ISO there (`.github/workflows/iso.yml`) and puts the ISO into a draft release,
which only the owner sees. Fetch it into `DIR` and test it. The release goes on
with that draft when it holds this very ISO and nothing else.

10 % of the computers get it at first, and at once all that chose the channel
"Test" (`apt-index-test`: the same version, without the slow start). If it breaks off half-way, the same command
goes on from there.

`release.sh test 0.1.1.1 DIR` publishes a small version, four numbers,
to the channel "Test" alone, for trying it on a real computer. An ISO of the same
version in DIR goes to GitHub with it, as a pre-release. Build both with
`NEXUS_VERSION=0.1.1.1`. The list of
all others is not touched, and the next release takes its place.
When it proved itself, `release.sh 0.1.1.1 DIR` gives the very same files to
everybody, 10 % at first, and the pre-release on GitHub becomes a normal one.
Its notes may be corrected before that: the list and GitHub give the new words,
the package keeps the old ones.

| Then | Does |
|---|---|
| `release.sh promote 50`, `promote 100` | gives it to more computers |
| `release.sh stop` | nobody more gets it; `promote` brings it back |
| `release.sh refresh` | signs the same list again, at least every 30 days |
| `release.sh status` | what both addresses offer now |

The packages live only in the GitHub release. The index stays on the server,
because it must change in one step and the files of a GitHub release cannot.
The list is a flat apt source, so its `Release` must say `Suite: apt-index` or
`apt-index-test`, the folder's name, or apt warns "Conflicting distribution".
Never add or change `Codename`: apt then refuses the list on computers that have
an older one, and they get no more updates. A published list gets the new `Suite`
with the next release, `promote` or `refresh`.

`tools/deb/release-test.sh` tries all of this with a thrown-away key and two
folders. The building and the tests of the ISO and of the update come before it,
by hand: see the skill `nexusos-dev`.

## What's new

Each version has one file, `docs/releases/VERSION.md`: a line on top, then New,
Better, Fixed and Known limits, in plain words, with at most three pictures. It is
the only place the text is written. `tools/release.sh` refuses a release without
it, and makes from it the GitHub notes, the package's changelog and the page below.

- **Before the update:** the system upgrade card shows the top line and the first
  points; "See what's new" opens all of it, also for versions that were skipped.
- **After the update:** one quiet notice at the first sign-in, "NexusOS 0.1.2 is
  installed. See what's new". No window opens by itself.
- **Later:** Settings > Update > History shows it for each installed version.

The text comes from the signed index or the installed package, never from a web
page, and is drawn as text and pictures only.

## The notification

Someone should hear of an update within hours, without opening Settings, and
without a server that knows who has NexusOS. So the computer asks: 5 minutes
after start, after waking up, and about every 4 hours at a random minute. Asking
costs a few hundred bytes while nothing has changed (`If-Modified-Since`).

- **New version:** "NexusOS 0.1.2 is ready", the top line of What's new, and the
  buttons "Update now", "Tonight" and "What's new". It stays in the notification
  centre. Shown for each new version, and again every three days while it waits. An
  install that failed at night is told, and not tried again for a day.
- **Security fix that matters:** the same, marked "Security". It comes at once,
  and again each day until it is installed.
- **Debian's security fixes waiting:** "Security: 3 fixes are waiting", at once
  and then daily while nothing will install them (switch off, or paused); with
  the switch on only after they have waited two days, for a computer that is
  never on at a quiet hour. Fixes from backports and Mozilla carry no security
  label and are not counted.
- **Installed, restart needed:** "Restart to finish", with "Restart now" and "Later".
- **Failed:** only when a person can do something about it.
- What installs by itself makes no notice; History shows it.

Do not disturb, full-screen games, presentations and screen sharing hold it back
until they end. It can be turned off in Settings > Notifications, except the
security kind. On metered networks it tells, but does not download.
