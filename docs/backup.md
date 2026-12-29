# Backup

Settings > Backup copies your folders to a USB disk, another disk or a folder
you choose, keeps older versions and brings files back. The copying is done by
[restic](https://restic.net), Debian's package, run as a separate program.

## The rule

NexusOS never deletes your files.

- The folders being backed up are only read.
- Bringing back never writes over or removes a file. A file that differs gets
  the date in its name.
- When the backup disk is full, nothing is removed to make room. It says so,
  and you decide.
- Older versions are all kept unless you choose to keep them for 1 month,
  6 months or 1 year. Settings says first that older versions are then removed
  from the backup disk. Only this computer's own versions are removed, only
  after a backup that worked, and never the newest one.

## Parts

| What | Where |
|---|---|
| Engine and the `nexus-backup` program | `crates/nexus-backup` |
| Settings page | `apps/nexus-settings/src/pages/backup.rs` |
| When it runs | `nexus-backup.timer`, `.path` and `.service`, systemd units of the person |

It runs as you, never as root, and nothing stays running between backups.

`nexus-backup run [--timer] | stop | check | list | browse <version> <folder> |
restore <version> <path> [--to <folder>]`

## When

- **Every day** (the start), **every week**, **when the disk is plugged in**, or
  **only when you ask**.
- The timer looks every hour, and after the computer was off.
- The path unit looks when a disk appears. It backs up only if a backup is due.
- A run may mount the chosen disk, the normal way, if it is not mounted.
- Not on the live system. One run at a time. **Stop** works at every step.

## What is copied

- Documents, Pictures, Music, Videos and Desktop to start with. Downloads and
  other folders can be added, or the whole home folder.
- Always left out: `~/.cache`, the Trash, caches that say they are caches,
  app caches of Flatpak, the backup itself, and other disks mounted inside a
  chosen folder.
- A file that cannot be read is counted and said. The rest is copied.

## Where

- A disk: the folder `NexusOS Backup/<computer name>`. The disk is known by its
  UUID, so its name and place may change. A folder that already holds something
  is never used for a new backup.
- Nothing is formatted. If the disk is not there, nothing is written, not even
  into the empty folder where it was.
- The disk your files are on is not offered as a disk. A folder on it can be
  chosen, after the words "This does not help when the disk breaks".
- **Network folders are not offered yet.** restic was not proved to work safely
  on a GVfs, SSHFS, NFS or SMB mount, so they are refused.

## Password

You may set one when you choose the place. It cannot be changed or added later,
and nobody can read the backup without it. It is kept in the login keyring so
that the timer can run. It is given to restic on its standard input, never as
an argument, variable, log line or setting.

What somebody with the disk sees:

- **Without a password:** everything. All files and their names can be read.
- **With a password:** not the files or their names. They do see that it is a
  restic backup, the folder name with the computer's name, how much data there
  is, and when it was written.

## Bringing files back

Choose a version, tick files or folders, then bring them back where they were
or into another folder. Files are first restored into a hidden
`.nexus-restore-…` folder beside the target and then moved, so nothing is
replaced. If this is cut off, that folder may stay; your files are unchanged.
It runs inside Settings, so closing Settings stops it.

On a new computer, **Use an existing backup** finds it, also under another
computer's name. Nothing is written to it until you ask for a backup.

## Without NexusOS

Any computer with restic 0.17 or newer can read it. Use the folder that holds
`config`, `data` and `keys`.

```sh
# the versions
restic -r "/media/you/DISK/NexusOS Backup/computer" snapshots

# everything in the newest one, into a new folder
restic -r "/media/you/DISK/NexusOS Backup/computer" restore latest --target ~/Restored

# one folder of it
restic -r "/media/you/DISK/NexusOS Backup/computer" \
    restore latest:/home/you/Documents --target ~/Documents-restored
```

It asks for the password. For a backup without one, add
`--insecure-no-password` to each command. Restore into a new, empty folder:
restic itself does write over files.

## What it says

No notice when a backup works. A notice, at most once a week for the same
thing, when the backup disk is damaged, when something needs you (full disk,
missing password and the like), or when there was no backup for 14 days
(3 weeks on the weekly plan).

Every 10 backups or 30 days it checks the backup and reads back a part of it.

## Tests

```sh
cargo test -p nexus-backup                                   # needs restic
cargo test -p nexus-backup --test engine -- --ignored --test-threads=1  # as root, uses loop disks
bash tools/dev/smoke/backup.sh                               # as root, the page, with pictures
```

Without restic the engine tests print `SKIP` and pass, so look for that word.

## Not tried

- A real computer, real USB disks and a real pulled cable. Pulling is tested
  with a disk image that starts refusing writes.
- The units under a real systemd session, so also the run when a disk is
  plugged in. Mounting and listing disks through a real udisks.
- exFAT, FAT and NTFS backup disks.
- A newly formatted ext4 disk belongs to root, so a backup there is expected to
  say that writing is not allowed.
- **Choose folder**, **Into a folder** and **Add folder** were not clicked in
  the page test. The page was not looked at in a narrow window.
- A file whose name is not valid text cannot be brought back alone, only with
  its folder.
- On a completely full disk, choosing to keep versions for a shorter time may
  free nothing, because removing happens after a backup that worked.
