# Removing NexusOS (design, not built)

For a computer with another system beside us. UEFI only; on BIOS, and when
NexusOS is the only system, the page says so and offers nothing.

## The record (first step, in the installer)

`apply` writes `/var/lib/nexus-installer/record.json`, and a copy on the EFI
partition in `EFI/nexusos/record.json`: PARTUUID of the disk's table, of every
partition **it created** (root, `/boot`, a second EFI partition), of the EFI
partition used, the partition that was made smaller and its old size, our
firmware entry, and whether we wrote `EFI/BOOT`. No record (0.1.0, or
installed by hand): nothing is deleted by guess.

## (a) In the installed system: Settings > System > Remove NexusOS

1. Says what goes (the boot entry and boot files; files and programs stay on the
   disk until (b)) and what to copy away first.
2. Looks for another system that can start: a firmware entry, not ours, not a
   removable drive or network, whose loader file exists. Windows: warn about
   the BitLocker recovery key. None found: stop.
3. Asks for the password (polkit `auth_admin`, never remembered).
4. A root helper that takes **no arguments** does, in this order, checking each:
   put the other system first in `BootOrder` and read it back; delete only the
   entry labelled NexusOS whose path holds our EFI partition's PARTUUID; delete
   `EFI/debian` only if its `grub.cfg` names our root file system, and
   `EFI/BOOT` only if the record says we made it and its files still match;
   restart. `EFI/nexusos` (the record) stays for (b). `update-esp` and the grub
   hooks must see the removal mark and not write the files back.

A power cut after any step leaves the other system starting.

## (b) The space: from the live USB only

"Remove NexusOS" in the installer: finds `record.json` on an EFI partition,
checks disk and every partition by PARTUUID, type and `os-release`, shows the
disk before and after, and deletes only the recorded partitions. It offers to
grow the recorded neighbour only if it lies directly before the freed space and
can be grown (NTFS not hibernated or dirty and not BitLocker; ext4 checked);
else the space stays free. Same safeguards as installing: plan fingerprint,
table backup, charger.

## Tests before it ships

Disk images only: beside Windows and beside Linux, each with every file of the
other system compared by checksum; a Debian installed over `EFI/debian`
afterwards; a changed table; a missing record; power cut after each step.

## Decided (25 December 2026)

- Without a record (a) does not run and nothing is deleted.
- (a) and (b) ship together. (a) alone would leave a system on the disk that no
  longer starts, and people would think the space is free.
- The installer writes the record from the next version it is changed in, before
  the page exists, so that computers installed from then on can use it.
- Computers installed with 0.1.0 have no record. For them only (b), from the live
  USB: it lists the partitions whose `os-release` says NexusOS, marks what it cannot
  be sure of, deletes nothing that was not ticked by hand, and never ticks an EFI
  partition itself.
