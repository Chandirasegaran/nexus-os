# Updating and upgrading NexusOS

Plan of 25 December 2026. Not built yet, except where "today" is said.

## Today

- Debian security fixes, Firefox and our backports kernel install themselves
  (`config/security/50unattended-upgrades-nexus`).
- The app manager updates packages, keeps an undo of the last update and puts
  "Undo the last update" in the boot menu when there is one.
- **Gap:** our own programs are plain files on the image, not packages. An
  installed system cannot get a newer NexusOS. This has to close before people
  depend on a release: step 1.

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
   network service running. `nexus-boot-good` already marks a good start. Two
   failed starts bring the old system back without asking.

A power cut is safe at each step: before the switch the old system starts, and
after it the installation is finished at the next start, as the app manager
does today.

## Step 3: a restore point for the whole system

Undo of single packages is not enough for a new version. Before one, a restore
point is made. Home folders are never part of it, so going back loses no work.

| File system | How | Space |
|---|---|---|
| btrfs | Snapshot of the system | Nearly none at first |
| ext4 (our default), xfs | `/usr` as hard links, real copies of `/etc`, `/boot` and the package lists | About 1 GB, then what the update replaces |

Hard links work because dpkg writes a new file and renames it over the old one;
the old one stays in the restore point. A checksum pass after the update finds
any file that was changed in place. Going back is done from the start-up
file, before the system is in use, and is in the boot menu as "Go back to
NexusOS 0.1". Two weeks later the restore point is offered for removal.

To be tested before it is trusted: that no package changes files in `/usr` in
place, and that services with data under `/var/lib` survive going back.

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
tried in a virtual machine: it starts, signs in, keeps changed settings. Not
built: the signed source and its key, the split into several packages.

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
