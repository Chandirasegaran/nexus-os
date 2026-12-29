# When memory runs out

**NexusOS never closes a program by itself.** Work that was not saved would be
lost. It warns while everything still answers, and the person decides.

## Before it is full

| Part | What it does | Where |
|---|---|---|
| zram | Compressed swap in memory, half of it, at most 4 GB, zstd, used before the swap file: more room and more time | `usr/lib/systemd/zram-generator.conf.d/50-nexusos.conf`; `vm.page-cluster=0` in `usr/lib/sysctl.d/60-nexusos.conf` |
| The warning | A notice with what takes the most, and a button to choose what to close | `crates/nexus-memory`, `crates/nexus-shell/src/memory.rs` |

(Paths under `usr/` are under `distro/overlay/`.) Debian's
`systemd-zram-generator` is a dependency of the `nexusos` package, so an
installed system gets it with its next update. zram starts with the restart the
update asks for.

## The warning

> **Memory is almost full**
> Firefox uses 3.1 GB, Photos 1.2 GB. Save your work and close what you do not need.
> [Choose what to close]

- The button opens the Task manager, which starts with the apps sorted by memory.
  "End task" there closes a window the normal way, so the program can ask to save.
- It comes in Do not disturb and during Focus, and it stays until dismissed.
  While the screen is locked it waits behind the lock.
- It is not repeated until all has been well for 30 seconds: more than half as
  much again available as the limit, or more than half of the swap free with more
  than 8 % (at most 800 MB) of memory available.

It is given when **either** of these is true:

| | Condition | Why |
|---|---|---|
| Nearly full | Available memory is 20 % or less (at most 1.5 GB) **and** swap is two thirds used (without swap: 10 %, at most 800 MB) | Little available memory alone is normal when much is open; the swap takes it |
| Filling fast | Available memory is 30 % or less (at most 2 GB) **and** at the present rate the memory alone is full within 20 seconds, or memory and swap within 90 | A fast filling leaves no time to wait for the swap; data that does not compress stops the computer when the memory is full, however much swap is free |

"Filling" must have gone on for 6 seconds without a pause, and the slowest 2 of
them are the rate: opening a big program takes much at once and then stops.

## Just before it stops answering: paused, not closed

> **Memory is full**
> Firefox is paused, because memory is full. Nothing in it is lost.
> [Continue] [Close]

The program that is filling the memory is stopped (`SIGSTOP`). It keeps all it
has and takes no more. It goes on where it was when the person presses
"Continue", or by itself once 30 % of memory (at most 2 GB) is available.
"Close" lets it go on and closes its windows the normal way. After either button
it is left alone for 5 minutes. No program is ever sent a signal to end.

**When:** available memory is 8 % or less (at most 800 MB) **and** one of: no
swap; swap four fifths used; every task waited for memory for a fifth of the last
seconds; full within 8 seconds at the present rate.

**Which** (`crates/nexus-memory/src/choose.rs`), at most one at a time:

- the person's own, started as an app (in the process tree of a window, at 200 in
  the kernel's order),
- large (a tenth of memory, at least 200 MB) **and** grown by 30 MB or more in the
  last seconds; of those, the largest,
- never the window manager, shell, lock, login, password window, session,
  portals, Xwayland, sound, the message bus, systemd, the Task manager,
  NexusOS's installer and updater; nor a program with `apt`, `dpkg` or another
  person's process (`sudo`) among its own,
- never one that uses the camera or the microphone or shares the screen,
- in a terminal the command and its shell, never the terminal. The notice says
  "python3 in Terminal", with "Choose what to close" in place of "Close": a
  command has no window of its own.

If none fits, nothing is paused.

**It cannot stay paused by accident:**

- Locking, sleep, sign out, restart and shut down let it go on first; behind the
  lock screen, where nobody could answer, nothing is paused.
- What is stopped is written to `$XDG_RUNTIME_DIR/nexus-paused` first, and a
  small `sh` waits for the shell to end. If the shell is killed, it lets
  everything go on; the next shell does the same from the file. Every process is
  checked by its start time, so a number used again is never signalled.
- The window manager sends a stopped program no pointer, wheel or keys
  (`crates/nexus-comp/src/stopped.rs`). Without that, moving the mouse over its
  window closed its connection, and it could not be used after going on.
  The shell is left out of this: nobody pauses it, and a click meant for it
  must not be lost when it stands still for a moment.

**What pausing can still do:**

- A paused program answers nobody. Pasting something it copied waits or gives
  nothing until it goes on; so does another program that asked it something.
- A server or a download in it may lose its connection after a long pause.
- A file or lock it holds stays held.
- Its window shows the last picture and does not say by itself that it is paused:
  the notice does.

## What it costs

No program of its own: a thread of the shell. It sleeps on the kernel's pressure
file (`/proc/pressure/memory`: tasks waiting 150 ms within 2 s; without rights
the kernel only allows such windows in steps of 2 s) and reads `/proc/meminfo`
every 5 s while more than 60 % is available, every 3 s above 35 %, and every
second below that, when warned, and after the kernel woke it. The looks at
intervals are needed: with much swap, memory can fill without any waiting.
Programs are looked through only when there is something to say.

## The kernel's last resort

The kernel's own out-of-memory killer cannot be switched off. When a program
takes memory faster than anybody can answer, it still ends one. It is told to
take an app: programs the person starts are at 200 in its order
(`nexus_ipc::expendable`), the parts of the desktop at 0, and the user's services
(sound, the message bus, the portal) at 100 instead of systemd's 200
(`usr/lib/systemd/user/*/50-nexusos-memory.conf`).

When that has happened the shell says so, naming the app if exactly one that had
a window is gone: "Firefox was closed by the system, because memory ran out."
It needs no rights: the kernel counts these ends in `/proc/vmstat`, and only one
seen within 30 seconds of memory being short is told.

`earlyoom` and `systemd-oomd` are not used: both close programs, and
systemd-oomd would end the whole session, which is one group.

## Tested

- Unit tests (`crates/nexus-memory`): when a warning and a pause come and when
  not; which program is chosen and which never is; stopping, going on, a process
  number used again, what an earlier shell left, the shell dying.
- `tools/dev/smoke/low-memory.sh`: the real desktop, with `meminfo`, the pressure
  and the kernel's count written by the test. Warning and list, pause, Continue,
  Close, a command in a terminal, locking, the shell killed; `strace` sees no
  signal to end. `tools/dev/smoke/stopped.sh`: a stopped program can be used again.
- A virtual machine with 2 GB (Ubuntu 24.04, kernel 6.8, emulated, 3 GB swap
  partition), real zram, the watcher without the shell
  (`crates/nexus-memory/examples/memory-watch.rs`), a stand-in for the desktop
  that touches 150 MB ten times a second, and a program that takes all memory
  (about 50 MB a second there):

| Its data | Warning before the pause | Longest delay of the stand-in |
|---|---|---|
| Compresses to about a third | 27 s | 0.14 s |
| Does not compress | 22 s | 0.25 s |

  Without the pause, data that does not compress left the machine not answering
  the test for 67 s, beginning at about the time where it is otherwise paused
  (one run; the pause came between 0 and 10 s before that point in two runs).

## Not tested, and known limits

- **A fast program gets a late warning.** The warning comes with 30 % of memory
  (at most 2 GB) left. A real computer can fill that in a few seconds; then the
  pause, or at worst the kernel, is what acts.
- Debian 13 itself, a real computer, a real disk or SSD, real Firefox, and a day
  of heavy use: the limits are from the arithmetic above and the runs, not from
  daily use.
- The shell's own memory is not locked in place. In the runs the watcher was in
  time; how long the notice takes to draw on a computer that is swapping hard is
  not measured.
- With fast compressed swap, the sign "every task waits for memory" may come
  later than in the emulated machine.
- A command running without any terminal or window is never paused, nor is a
  program that fills memory only through shared memory.
