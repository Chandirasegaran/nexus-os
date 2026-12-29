# Settings > System > Boot menu

What GRUB shows at the start, without a terminal. The rule above all others: a
wrong click, a power cut or a fault here must never leave a computer that does
not start.

## The page

- **Systems:** the entries as a list with their logos (NexusOS, Windows, other
  Linux, firmware settings). Drag, or Alt+arrow keys, to change the order. For
  each: "Start by default", rename, show or hide. NexusOS can be moved but not
  hidden, so that there is always a way back to this page.
- **Scan for systems:** looks on all disks, shows what it finds as it goes, and
  marks new and vanished ones. Read only; a Windows that sleeps is not touched.
- **Start by default:** a certain system, or the one used last (only offered
  where GRUB can write its environment file).
- **Waiting time:** off, 1 to 60 seconds, or no limit. With "off", one press
  of Esc in about the first second and a half still opens the menu; more presses
  go on to GRUB's command line. Holding Shift works only on BIOS. The page says
  what works on the computer.
- **Restart into:** once, without changing the default. Also in the power menu (Win+X: "Restart into…" opens this page).
- **Look:** follow the accent, plain, text size.
- **This computer's own order (UEFI):** shows which loader the firmware starts
  first, and offers "Put NexusOS first" when Windows has taken the place.
- **Advanced:** older kernels in a submenu, safe graphics, extra kernel words.
- **Restore the standard menu**, always there.

Changes are collected and applied together with "Apply"; a picture of the menu
shows the result first.

## How it is done

- The choices are data in `/etc/nexus/boot.json`: entry ids, order, hidden, names,
  default, time. No shell text. `nexus-system` checks every field, has the usual
  password question, and offers only: scan, apply, restart into, put first, restore.
- Entries are known by a stable id (partition UUID and kind), never by position,
  so a new kernel does not change the default.
- The order must survive kernel updates, so it is applied whenever `update-grub`
  runs, by whatever program, not once afterwards.
- Apply: build the new menu beside the old one, check it with `grub-script-check`,
  check that a NexusOS entry with an existing kernel and initrd is in it, keep the
  old one as `grub.cfg.before`, sync, rename. If a check fails nothing changes.
- With choices that cannot be read, the standard menu is made.
- GRUB cannot write to every `/boot` (Btrfs, LVM, LUKS). There "restart into"
  through `next_entry` would repeat for ever: use the firmware's `BootNext`, or do
  not offer it.
- Never written: other systems' partitions and loaders. The firmware's order is
  changed only by "Put NexusOS first", which moves one entry and deletes none.

## How the order is applied at every update-grub

The package diverts Debian's `grub-mkconfig` to `grub-mkconfig.debian` and puts a
short shell script in its place (`/usr/share/nexus/boot/grub-mkconfig`).
`update-grub`, a new kernel's hook, a grub upgrade and a person at a terminal all
come through it. With no `/etc/nexus/boot.json`, or for any other output file, it
only starts Debian's script. With choices it runs
`nexus-system-helper boot-menu`, which lets Debian's script write the standard
menu to a file beside `grub.cfg`, rearranges it, checks it and renames it into
place. If that fails in any way, the script goes on to Debian's and the standard
menu is made.

Why this way and not another:

- A script in `/etc/grub.d` can only add text; it cannot move what earlier
  scripts wrote (rewriting `grub-mkconfig`'s output file from inside it would
  depend on its insides).
- Running after `update-grub` (a kernel hook, a wrapper of `update-grub` only)
  misses callers, and leaves a moment with the wrong order.
- Debian's own last step is `cat grub.cfg.new > grub.cfg`, which a power cut
  can cut in two. Ours is a rename.

The diversion is Debian's own means: an upgrade of grub writes to
`grub-mkconfig.debian` and our script stays.

In the menu, the top-level blocks holding an entry are moved, renamed or left
out, each still between the `### BEGIN /etc/grub.d/...` lines of the script that
wrote it. Everything else stays. Default, waiting time and look are added at the
end, where GRUB's last word counts. NexusOS's older kernels, "Undo the last
update" and the "Go back to NexusOS" entries of restore points follow NexusOS;
they keep their names, and the undo entry stays behind its own condition. After
two bad starts of a new version "Go back" is chosen over the person's default
and the menu waits (`/etc/grub.d/99_zz_nexus_restore`, `docs/upgrades.md`,
step 3).

## The service

`org.nexusos.Boot1` (`nexus-boot.service`, `nexus-system-helper boot`) is a unit
of its own: it writes `/boot` and mounts disks read only for the scan, which the
other helper must not be able to. Methods: `State` (polkit
`org.nexusos.system.boot.look`, free at the screen), `Scan`, `Apply`,
`RestartInto`, `PutFirst`, `Restore` (`...boot.change`, asks for a password).
From SSH or a session that is not on the screen all are refused.

Files: `/etc/nexus/boot.json` (and `.before`), `/boot/grub/grub.cfg.before`,
`/var/lib/nexus/boot/entries.json` (every entry, hidden ones too, for the page).

## Limits

- Extra kernel words go to the NexusOS entry only, not to the older kernels,
  which stay in the menu as the way back.
- On Btrfs, LVM, RAID or an encrypted `/boot`, GRUB cannot write: "the one used
  last" is not offered, and "restart into" only works for Windows and the
  firmware's settings (through the firmware).
- A power cut leaves the old menu or the new one. It can leave the new menu with
  the old `boot.json`; the next `update-grub` then applies the old choices.
