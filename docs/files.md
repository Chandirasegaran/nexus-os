# Files

A native Rust app on `nexus-app`, in the look of `prototypes/desktop` (tab
"Files"). Keys and behaviour as people know them from the Windows file manager.
People's files are at stake: when unsure, it stops and asks; it never loses data.

## Window

- One line at the top: tabs (new, close, reorder, move to a new window, middle
  click opens and closes, restore the closed one), then window buttons.
- Second line: back, forward, up, path as clickable parts (click the empty part
  or Ctrl+L to type, with completion), search field.
- Third line: New, Cut, Copy, Paste, Rename, Delete, Sort, View, more. Icons with
  names in tooltips; it changes with the selection ("Empty trash", "Extract").
- Left: Home, Documents, Downloads, Music, Pictures, Videos, own pins (drag to
  add and sort), Recent, Trash; disks with free space bar and eject; network.
  "Disks" opens a page with a card for each disk and partition (system ones such
  as /home too); a click opens it, mounting or unlocking it first.
- Right, can be hidden: preview and details.
- Bottom: number of things, selection and its size, zoom of the icons.

## Views

Large, medium and small icons, list, details with columns (choose, sort, resize),
tiles. Remembered per folder. Group by name, date, type, size. Hidden files with
Ctrl+H. Only visible rows are built, so a folder with 100,000 files scrolls
smoothly. Folder changes from outside appear by themselves (inotify).

## Working with files

- Cut, copy, paste (also to and from GTK, Qt and Firefox), drag and drop in and
  out: move on the same disk, copy to another, Ctrl copies, Shift moves.
- Copy and move run in the background with progress, speed, time left, pause and
  cancel, queued per disk. Clash window: replace, keep both, skip, for all, with
  both files' size and date. Reflink or `copy_file_range` where possible. Times,
  modes, links and extended attributes are kept. A cancelled or failed copy
  leaves no half file under the real name (written as a hidden partial name, then
  renamed). Moving to another disk deletes the source only after the copy is
  complete and flushed. Free space is checked first. Drives without Unix rights
  (FAT, exFAT, NTFS) and names they refuse are handled with a clear question.
- Undo and redo for move, copy, rename, delete to trash, new. Undo never deletes
  something changed since.
- Delete goes to the trash (freedesktop.org Trash standard, also on other disks);
  Shift+Delete asks. A disk without trash asks too.
- Rename in place (F2, name without ending selected), many at once with a
  preview (pattern, number, replace).
- New folder, new file from templates, link, "Open with" and default program,
  properties: size counted in the background, rights, owner, hash, open with.
- Properties (Alt+Enter, `src/properties.rs`) is for one thing or many: rename,
  what opens it with a list to change the default, place, size and size on disk,
  made, changed and opened, read-only, permissions, the dimensions of a picture
  and the length of a sound. Closing it stops the count.
- Open terminal here, copy path, compress (zip, tar.zst, 7z), extract. Archives
  cannot write outside the target (`..`, absolute names, links) or fill the disk
  without a question.
- Protected places: "Open as administrator" through GVfs' `admin:` or a helper
  with the password window; the app itself never runs as root.
- **Programs are never started by a double click because they are marked
  executable.** Scripts and unknown binaries ask: run, open in editor, cancel.
  `.desktop` files outside the system folders are shown as files and ask, with
  the real command. AppImage goes to the app manager.

## Pictures for kinds of files

One table, `crates/shell-core/src/filetype.rs`, gives the words of the Type
column and the picture. Files, the file chooser, search and Recent in Start and
the archive window all use it. The drawings are our own, in
`assets/icons/files`: the shape and the sign say the type, not the colour alone
(a package is a box, a disc image a disc, a font its letters).

- The name decides: whole names (`Makefile`, `SHA256SUMS`), then the longest
  ending first (`tar.gz`), then the system's shared MIME list.
- The first bytes decide when the name says nothing, or when a clear picture or
  PDF is named as something else (a JPEG named `.txt`). They are read only for
  files on screen that may have a preview or whose name says nothing, on the
  preview thread; in List view and search the name alone decides.
- A link whose target is gone shows as a broken link.
- There are no desktop icons in NexusOS, so there is nothing to show there.

## Search and preview

Search in this folder and below while typing, by name, then content on demand;
filters for type, date, size. Runs in the background and can be stopped.

Previews in the icon views, tiles, details and the file chooser's grid. List
view has small fixed icons and no previews.

| Files | Preview | Made by |
|---|---|---|
| png, jpg, gif, webp, bmp, tiff | the picture | our helper |
| svg | the drawing | resvg |
| heic, heif, avif | the picture | `heif-dec` |
| camera raw | the JPEG the camera put inside; the raw data is not developed | our helper |
| pdf | first page, with a PDF mark | `pdftoppm` |
| film | a frame, with a film mark | `ffmpegthumbnailer` |
| music | the cover in the file, with a note mark | lofty |
| epub | the cover, with a book mark | our helper |
| fonts (ttf, otf, ttc) | "Aa" in the font | resvg |
| text, Markdown, scripts, code, data, settings, logs, csv | the first lines | resvg |

These show only the picture of their kind:

- Keys and certificates: their contents must not end up in the thumbnail cache.
- AppImage: with what we ship, getting its icon means running the program, and
  browsing a folder must not do that.
- Office documents and OpenDocument drawings: not done yet. Many carry a small
  picture of themselves inside the file, which could be shown as epub covers are.
- cbz and fb2 books: not done yet, though the file holds the pictures. mobi,
  azw3, cbr and djvu: we have no reader for them.
- woff and woff2 fonts: they are packed, and the font reader takes ttf, otf and
  ttc only.
- Archives, programs and disc images: there is no picture to show.
- List view, for every kind: it is the compact view. Its icons do not grow with
  the zoom; use Details, tiles or an icon view to see previews.

Previews use the shared cache and are made by a separate process (bubblewrap, no
network, read-only file access, limits on memory and time), because broken files
are a common way of attack. Without the fence only plain pictures are read.
Films and songs of any size get one; other files up to 200 MB. Nothing is made
on its own for files on network places (gvfs); Space still shows one.

On Space: the picture above, or for text the text itself, or the facts.

## Disks and network

UDisks2: mount on click, unlock LUKS, eject safely ("still writing" is shown),
format only through GParted (bundled, root through our password window). Phones (MTP) and cameras, SMB, SFTP, WebDAV,
Google Drive if the packages are there: through GVfs, whose mounts appear as
folders. A slow or lost network never freezes the window: every file access is
off the UI thread.

The Disks page also shows what each disk says of its health, under its card:
"Healthy, 34 °C", "Failing: copy your files to another disk", or nothing when
the disk says nothing. It comes with the list of disks, off the UI thread.
`nexus-files --disks` opens the page (docs/disk-warnings.md).

## File chooser for all apps

`nexus-files --choose` is the open and save window for Firefox and others, behind
`nexus-portal` (FileChooser). Second step, after the app.

## Desktop shortcuts

Win+E opens it. Ctrl+T, Ctrl+W, Ctrl+Shift+T, Ctrl+Tab, Alt+Left/Right/Up, F5,
Ctrl+A, Ctrl+Shift+N, Ctrl+1 to 6 for views, Ctrl+wheel for size, type to jump,
Alt+Enter for properties.

## Tests

- File work on real loop-free container folders and tmpfs: copy, move, clash, every
  error (no rights, disk full, name too long, source gone, target inside
  source, link loops, special files, read-only), kill the program at random
  moments 200 times: the source or the complete target is always there.
- Names with newlines, invalid UTF-8, emoji, Tamil, right-to-left marks (shown
  so that they cannot fake an ending).
- Hostile archives and `.desktop` files. Trash standard against `gio trash`.
- 100,000 files: first rows in 0.3 s, memory under 150 MB, scrolling at the
  screen's rate. Start under 0.4 s, empty window under 80 MB, no frames idle.
- Smoke run with real clicks, keys and drag and drop, pictures dark and light.
- A table of names to pictures and words (`filetype.rs`); no two kinds with the
  same drawing; every drawing renders and is small. With `NEXUS_OVERVIEW=file`
  the test writes all of them at 16, 32 and 96 px on light and dark.
- `tools/dev/smoke/files.sh` opens a folder of every kind and one of everything
  with a preview. The test image has no `pdftoppm`, `ffmpegthumbnailer`,
  `heif-dec` or working bubblewrap: stand-ins draw those three, and the fence is
  not tried there. Real PDF, film and HEIC previews need a real computer.
