# A richer look for Settings and the installer

Asked for on 24 December 2026: both look too simple and generic. Settings
should be sorted into categories like the one in Windows, with animated
icons, and the installer should be a modern setup window. This is done after
the editor, installer, search panel and lock screen are in. Only the look and
the order of pages change: the settings rows, the installer's engine and its
safety questions stay as they are.

The prototype is `prototypes/settings/index.html`. The user said yes to it on
24 December 2026 and asked for real partition tools in the installer as well.
The prototype decides the look and the order of pages. It is not the list of
functions: a setting that does not work yet is left out, never shown dead.

## Settings

- **Home**: the first page. This computer (name, picture, model), then live
  tiles for network, Bluetooth, battery and updates, then the settings used
  most. Nothing on it is a dead picture: every tile opens its page.
- **Categories** in the side bar, each with a coloured icon, and the user's
  picture and name above them: Home, System, Bluetooth and devices, Network
  and internet, Personalize, Apps, Accounts, Time and language, Accessibility,
  Privacy and security, Update.
- **Two levels**: a category opens a page of large rows (icon, name, one line
  of help, the present value, arrow), and a row opens its page. A path at the
  top ("System > Display") goes back. Display, Sound, Notifications, Power,
  Windows and workspaces, Shortcuts and About are found under System.
- **A picture at the top** of pages where it helps: a live preview of
  wallpaper and accent, the screens in their places, the battery's day.
- A page not built yet is not shown.

## Installer

- One wide window without the plain step list: a thin line of steps at the
  top, one question a page, large choices as cards with a picture.
- Welcome shows the Power ring and the wallpaper opening behind it.
- "Where" draws the disk before and after, and the parts move as the slider
  moves. Windows and Pop!_OS keep their own names and colours.
- While it installs: the ring fills with the real progress, and a few calm
  pages show what NexusOS can do. The log stays one click away.
- The end: a tick made from the ring, and what to do with the USB stick.

### Partitions by hand

The page "Partitions by hand" of the prototype, working on a copy of the disk:

- **Choose** a part of the disk in the picture or in the list under it.
- **Create** in free space: size, use, file system.
- **Use** a partition as system (`/`), home (`/home`), boot (`/boot`), swap or
  other files (`/data`), each at most once. An existing home may be kept with
  its files; system, boot and swap are always formatted.
- **Format** (ext4, btrfs, xfs; `/boot` always ext4), **shrink** Windows and
  ext4 with the engine's tested code, **delete** after typing the partition's
  name. Growing and moving partitions are not offered.
- **Undo**, **Start again**, and **Suggest for me** (60 GB system, the rest
  home; one system partition when less than 100 GB is free).
- The list "What will change" and the reasons why Next is off are always in
  view. Nothing is written before the last question.

Never touched: the EFI partition (not formatted, not deleted; our files are
added), anything in use, dynamic disks. BitLocker and hibernated Windows cannot
be shrunk. Deleting or formatting another system asks for its partition's name
and is listed in red on the last page. The engine checks everything again by
itself and does not trust the window; partitions are matched by their unique
ID and first sector, so a changed disk stops the installation before writing.
With encryption, system, home, swap and other files are encrypted when they
are new or formatted; a kept home stays as it is, and the page says so.

## Animated icons

- Our own SVG icons, drawn natively in Rust from their parts. No web view, no
  video.
- They move once, 0.2 to 0.6 s, when the page opens or the value changes:
  Wi-Fi arcs rise, the bell swings, the battery fills, the sun turns to a
  moon. They do not loop, except while something is truly going on.
- With "reduce motion" on, they stand still. An open window with nothing
  moving draws 0 frames.

## Tests

- The smoke tests of both programs stay green, and every setting can still be
  found by search.
- Pictures of each page in dark and light, at 100, 150 and 200 %.
- Settings opens within 0.3 s and stays within its present memory plus 10 MB.
