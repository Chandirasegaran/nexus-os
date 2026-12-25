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
- **Waiting time:** off, 1 to 60 seconds, or no limit. With "off", Shift or Esc
  still opens the menu, and the page says so.
- **Restart into:** once, without changing the default. Also in the power menu.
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
