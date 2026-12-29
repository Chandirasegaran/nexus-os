# Text editor and Task manager

Plan of 24 December 2026; both are built. Native Rust on `nexus-app` and `nexus-ui`; the looks
are `prototypes/desktop/project/Editor.dc.html` and `Monitor.dc.html`. Dark by
default, tabs and window buttons on one line. Both work with the keyboard alone.

## Text editor (`apps/nexus-edit`, `org.nexusos.TextEditor`)

### What it does

- Tabs, as in Files and Terminal: reorder, drag out, reopen closed, middle click
  closes. A file that is already open is shown, not opened twice.
- Undo and redo without a limit for one session, typing grouped into words.
- Find and replace: case, whole words, regular expressions, all matches marked,
  count shown. Go to line.
- Line numbers, current line, wrap on or off, tab width, spaces or tabs found
  from the file, matching brackets, block indent, move and copy lines, several
  cursors (Alt+click, Ctrl+D).
- Colours for common languages, from the file name or first line.
- Status line: line and column, characters selected, language, encoding, line
  ends, spaces. A click changes each.
- Zoom, print through the desktop's print window, full screen.
- Tamil, emoji, right-to-left text and input methods work, and the cursor steps
  over whole letters.

### Never lose a word

- Saving writes a new file beside the old, syncs it, then swaps it in. Owner,
  rights and extended attributes stay. A symbolic link stays a link: its target
  is replaced. A file with several hard links, or in a folder that cannot be
  written, is written in place after a backup copy.
- Unsaved text is kept in the user's state folder (mode 0600) two seconds after
  the last key. After a crash or power cut everything comes back, marked as not
  saved. Closing the window keeps unsaved tabs too, like Notepad today.
- A file changed by another program: reload by itself if nothing is unsaved,
  otherwise ask, with the difference shown.
- Encoding is found (UTF-8, UTF-16 with mark, Windows-1252) and kept; so are
  line ends and a missing last line end. Bytes that do not fit the encoding are
  never dropped: the file opens read only until the user picks.
- Disk full, no right to write, folder gone: the text stays, words say what to
  do. A file of root opens read only. Saving it asks for the administrator's
  password through polkit and a small helper that writes this one file, never by
  running the editor as root.

### Limits

Opens a 10 MB file in 0.3 s and a 500 MB file in 3 s, in parts, with colours off
above 20 MB. A key shows in the next frame. 60 MB with an ordinary file.
A line of 5 MB (minified code) must not freeze it.

## Task manager (`apps/nexus-tasks`, `org.nexusos.TaskManager`)

Opens with Ctrl+Shift+Esc, from the task bar's menu and from Ctrl+Alt+Delete.
Icon: Heartbeat. It must open and work when the computer is badly overloaded.

| Page | What it shows |
|---|---|
| **Apps and processes** | grouped by app (from its systemd scope or unit), then single processes: name, processor, memory, disk, network where the kernel tells it cheaply, graphics; sort, search, tree |
| **Performance** | processor (total and each core, speed, temperature), memory (used, cached, swap, zram), disks, network, graphics (Intel, AMD, NVIDIA), battery power; graphs of 1, 5 and 60 minutes |
| **Start-up** | autostart programs and user services, on or off, with the time each took |
| **Services** | system and user services: state, start, stop, restart, log |

- **End task** asks the window to close first; after 5 seconds it offers to end
  it now. A process of root or a system service needs the administrator's
  password through polkit.
- What the desktop cannot run without (compositor, shell, session, PID 1) says
  so before it is ended.
- Pause and go on, priority, open the file's folder, copy the details.
- A process number may be reused: before a signal, the number and start time are
  checked and a pidfd is used.
- Memory is the proportional share (PSS) for the chosen group, with the cheap
  value for the list. "Used" leaves out what the kernel can free at once.
- Values update every second, not at all when the window is hidden. Below 1 % of
  one core and 50 MB while open.
- Names and command lines come from other programs: control characters are shown
  as marks, never obeyed.

## Tests

- Editor: 500 random edits against a plain string, undo back to the start; save
  killed at 200 random points leaves the old or the new file, never a part;
  every encoding and line end there and back byte by byte; full disk; link and
  hard link; file changed outside; crash and return of unsaved text; time and
  memory limits above.
- Task manager: values against `ps`, `/proc` and `free`; end, pause and kill of a
  real process and of one that ignores the request; reused number; a process
  that vanishes; 2000 processes; use of processor and memory; opens while every
  core is busy and memory is short.
- Both: smoke scenario, dark and light picture, keyboard only.
