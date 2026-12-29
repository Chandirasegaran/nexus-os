# Disk warnings

Two things lose files without a word: a disk that is dying and a disk that is
full. `nexus-disks` (crate `crates/nexus-disks`) says both in time.

## The rule: nothing is ever deleted for the person

NexusOS never deletes a person's files by itself because a disk is full, also
not from Trash, Downloads or a cache of theirs. It only warns, early enough to
act, and opens a place where the person looks and decides. No button deletes at
once and nothing is cleaned up by itself. Whatever removes something shows what
it is and asks first. `nexus-disks` writes one file, its own state file; the
test `disk-warnings.sh` checks that nothing else changes.

## When it looks

A user timer (`nexus-disks.timer`): three minutes after sign-in, then about
every half hour, at low priority. With nothing to say the program ends at once.
While a notice is up it stays, so that the button works, and looks again every
half hour. It does nothing on the live system, where the installer runs.

## Health

UDisks2 reads SMART itself about every ten minutes and leaves a sleeping SATA
disk asleep (only its first read after it starts wakes one). `nexus-disks` and
Files only read its properties, as the person: no password, no root code, no
smartmontools. It does the same for NVMe (udisks 2.10 refreshes NVMe health in
the same round), so `SmartUpdate` is never called.

| Disk | Failing when |
|---|---|
| SATA (`Drive.Ata`) | `SmartFailing`: the disk's own verdict |
| NVMe (`NVMe.Controller`) | `SmartCriticalWarning` has `spare`, `degraded`, `readonly` or `volatile_mem` |

Not a warning: a high temperature, bad sectors or other raw values, and a failed
self-test. A false alarm makes people ignore the real one. A disk with SMART
off or unsupported, or never read (`SmartUpdated` 0), says nothing.

The notice is critical, so it shows also with do not disturb, once for each disk
at each start of the computer while it is true. Its button opens the Disks page
of Files. The model name comes from the hardware: control, direction and markup
characters are removed and it is cut at 40 characters.

USB disks have health only where their adapter passes SMART through and UDisks2
reads it; many do not, and NVMe disks in USB cases never do.

## Room

Looked at: the system disk, the home folder's if it is another, and `/boot` if
it is a partition of its own of at most 4 GB (an encrypted install: full, it
stops updates). Only disks of this computer: not network folders, the live
system, read-only or removable ones. Room means what a normal user can use.

| | First notice below | Stronger, below |
|---|---|---|
| Disks | a tenth free, at most 5 GB | 1 %, at most 500 MB |
| `/boot` | 200 MB | 80 MB |

The first notice comes early, while saving and updates still work. A 20 GB disk
is told at 2 GB, a disk of 50 GB and more at 5 GB.

Each is said once. It is said again only after the free space reached twice the
first limit and then fell anew. The state is kept in
`$XDG_STATE_HOME/nexus/disks-said.json`, also across restarts. With do not
disturb, a full-screen program or a shared screen these notices wait for a later
look.

The button opens Disk Usage Analyzer on the person's files (on the system disk
when home has its own), or for `/boot` the Updates page of Apps, where "Packages
nothing needs" (old kernels too) are listed by name before "Clean up" removes
them.

## Tests

`cargo test -p nexus-disks`: every NVMe warning, unknown values, once per
start, the limits from 20 GB to 8 TB, which file systems count.
`tools/dev/smoke/disk-warnings.sh`: a stand-in UDisks2 and notification service
on buses of its own, a small ext4 file system that is filled, the real notices
and the Disks page. The part about room needs root and a loop device and says
`SKIP` without them, as on GitHub's machines.

Not tried: real disks, so no real SMART data, sleeping disk or USB adapter; a
real separate `/boot`; the timer in an installed system.
