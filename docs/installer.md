# Installer with screens

Plan of 24 December 2026. The engine (`apps/nexus-installer`: `probe`, `plan`,
`apply`) stays and learns about computers with more than one system. The window
is a new program, `apps/nexus-setup` (`org.nexusos.Setup`), native Rust on
`nexus-app` and `nexus-ui`, dark by default. It runs as the live user, never as
root: it starts the engine through `pkexec` and talks JSON with it.

First target: a Lenovo Yoga Slim 7i with Windows 11 and Pop!_OS, where NexusOS
becomes the **third** system. Losing either of them is the worst fault possible.

## Screens

One question each, Back and Next at fixed places, everything by keyboard, a line
of steps at the side. Nothing is written before the last question.

1. **Welcome:** language (English, Tamil), try or install. Also opened from a
   notice and an icon on the live desktop.
2. **Keyboard:** layout with a field to try it in.
3. **Network:** the Wi-Fi list, can be skipped. Everything needed is on the
   stick.
4. **Where:** a picture of each disk with what is on it, in names people know:
   "Windows 11, 310 GB, 120 GB free", "Pop!_OS 24.04", "Free". Choices below it,
   the ones that are impossible greyed with the reason:
   - **Beside the systems that are here:** takes room from one of them, a slider
     for how much, limits shown.
   - **In the free space.**
   - **Erase this disk:** names every system that would be lost, and wants the
     disk's name typed.
   - **By hand:** choose partitions.
   Encryption is a switch here, with a passphrase field and what losing it means.
5. **You:** name, account name, computer name, password twice with a strength
   line; time zone found from the network or a list; clock 12 or 24 h.
6. **Extras:** Microsoft fonts with the licence, NVIDIA driver only where there
   is such a card.
7. **Check:** the disk picture before and after, every change in plain words,
   what stays untouched by name. The button says what it does: "Install beside
   Windows and Pop!_OS".
8. **Installing:** real progress from the engine, what happens now, a log that
   opens. The computer does not sleep, lock or turn off; closing asks.
9. **Done:** restart, take out the stick. Or what went wrong, whether anything
   was changed, and how to save the log.

## More than one system

- The probe names every system: Windows (version, BitLocker, hibernated, dirty),
  Linux (from `os-release`, read-only mounted, journal not replayed), unknown.
- **Room from Windows** as today. **Room from Linux:** ext4 only, unmounted,
  checked with `e2fsck`, shrunk with `resize2fs`, file system first and then the
  partition. Encrypted, LVM, btrfs or damaged: refused, with the way out in
  words ("Make free space in Pop!_OS or Windows, then choose Free space").
- **BitLocker or Windows device encryption on:** Windows cannot be shrunk here.
  The words tell how to make free space in Windows' own Disk Management, which
  works with it on, and to keep the recovery key at hand.
- **EFI partition:** the one that is there is used if it has 30 MB free, and
  never formatted. We add `EFI/debian` and nothing else (Debian's signed GRUB
  reads only that folder; a partition that already has one is not used):
  `EFI/Microsoft`, `EFI/systemd`, `EFI/BOOT`, `loader/` stay byte for byte. Too
  small or taken: a second one in the new space.
- **Firmware entries:** add ours and put it first; every other entry and its
  order stay. A failed install puts the order back.
- **Our boot menu** lists Windows and the other Linux by name. A Linux that uses
  systemd-boot (Pop!_OS) is started through its own loader, so its kernels and
  updates stay its own business. Fallback for each: the firmware's boot menu.
- Clock in local time, as Windows wants it. The other Linux may show a wrong
  time: the Done page says so with the command that fixes it there.
- Swap, home and hibernation areas of other systems are never used or mounted.

## Safety

- The plan has a fingerprint of the disk. `apply` refuses if anything changed
  since, on battery below 50 %, or if the disk is in use.
- Table, and first and last megabyte of each partition that is changed, are
  saved before writing to `EFI/nexusos/backup` on the EFI partition that is
  there (a copy in memory where there is none), then to the new system in
  `/var/lib/nexus-installer`, with `restore.sh` to put the table back.
- Every step is known to be harmless when cut by power loss, or named as not.
  Making a system smaller wants the charger, whatever the battery's charge.
- `ntfsresize` by itself lets the disk store "the file is here now" before the
  file is there, and a power cut then cost a file its content (72 MB of 300 in
  a test). It runs with `libnexus_write_order.so` (`crates/nexus-write-order`),
  which waits for the disk before each such record. Without the library the
  install stops before the first write. After a cut Windows checks its disk once.
  `tools/dev/ntfs-order.sh` tries the worst cut at every record: 25 of 31 cost a
  file its content before, none now. It adds about 2 ms for each moved file.
- `resize2fs` 1.47.2 (its source read): it copies all blocks to free ones, has
  the disk store them (`fsync`), and only then changes the inodes. A cut may
  leave a file system that needs `e2fsck`, and the installer says so. The cuts
  of `powercut-linux` cost no file.
- Secrets go through stdin only, never in a file, log or command line.

## Live desktop

The installer is pinned to the task bar and a notice at start-up offers it. The
live user's screen never locks (it has no password). While installing, sleep,
lock, blanking, the lid and the power key are held off.

## Tests (virtual disks only)

- Everything the engine has today.
- Three systems: Windows-like disk (as today) plus a small Linux with
  systemd-boot in the same EFI partition; free space, room from Windows, room
  from Linux. After each: every file of both others unchanged by checksum, both
  start from our menu and from the firmware, ours starts, firmware entries kept.
- Pop!_OS's encrypted layout (LUKS and LVM): refused, and nothing written.
- EFI partition of 100 MB nearly full. Two disks. 4K sectors.
- Power cut at 20 moments while room is taken from Linux.
- The window driven by keyboard and by mouse in QEMU through a whole install,
  pictures of each screen, dark and light, 1280x800 and 2880x1800 at 200 %.
- A wrong confirmation, a full stick, an engine that dies: words, no harm.

Run them with `tools/iso/test-install.sh`; the window also against a stand-in
engine in `tools/dev/smoke.sh setup`.

## Not done yet

- Time zone from the network (it is chosen from a list).
- Engine messages, the list of changes and the warnings are English only.
