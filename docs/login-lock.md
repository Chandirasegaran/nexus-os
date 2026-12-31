# Login, lock screen and password window

Phase 3. Dark by default, wallpaper and accent of the user. Look: large clock
and date, below them the user's picture and name, one field, and the ways to
sign in as small icons under it. Motion as in "Boot, as one shot" of `PLAN.md`.

## Programs

| Program | Runs as | Job |
|---|---|---|
| `nexus-greeter` | `_greetd`, inside `nexus-comp --greeter` | Login screen. Talks to greetd only |
| `nexus-lock` | the user | Lock screen, through `ext-session-lock-v1` |
| `nexus-ask` | the user | Password window: polkit agent for the session |
| `nexus-authd` | root, socket-activated, sandboxed by systemd | Keeps and checks PINs |
| `pam_nexus_pin.so` | in the caller | Asks `nexus-authd`; no logic of its own |
| `pam_nexus_keyring.so` | in greetd | The same module under a second name: [the keyring](#the-keyring-after-a-pin-or-a-face) |
| `nexus-faced` | its own user, socket-activated, sandboxed by systemd | Face unlock: [face-unlock.md](face-unlock.md) |
| `pam_nexus_face.so` | in the caller | Asks `nexus-faced` for yes or no |
| `nexus-auth` (library) | | The shared state machine, field and views. No GPU, no D-Bus: all of it unit-tested |

The old `crates/nexus-greeter` keeps its greetd message format; its simulated
fingerprint and face states go.

## Signing in

- **Password always works.** PAM decides, never our own code.
- Password or PIN, and fingerprint or face, are two separate PAM conversations
  running at once, as GDM does it. The first yes wins, the other is cancelled.
  Services: `nexus-lock`, `nexus-lock-touch`, and greetd's own.
- PAM runs in a child process. A module that hangs or crashes costs that child,
  not the screen. Only the exact success result counts; end of file, a crash, a
  signal or a timeout is a no.
- **PIN:** 4 to 32 characters, offered after a password login, also in the
  password window (decided by the user, 24 December 2026); never for `sudo`,
  SSH or the text console. `nexus-authd` stores argon2id hashes in a root-only
  directory, bound to this computer through `systemd-creds`. Whether the TPM
  takes part in that is not confirmed inside the service's unit:
  `/dev/tpmrm0` belongs to the group `tss`, which the unit does not have. The
  attempt counter is written to disk **before** the check. Five wrong PINs switch
  the PIN off until the password was used. The service takes the user from the
  socket's peer credentials and lets a user set only their own PIN, with their
  password. A request that is not all sent within 3 seconds is dropped, and one
  account holds at most half of the 8 places and 2 are root's alone, so that
  programs cannot keep others from their PIN or from signing in.
- **One box, one secret at a time**, as on Windows. With a PIN that works now,
  the lock screen, the login screen and the password window start with "PIN" and
  offer "Use password instead" (there "Use PIN instead"), by Tab and Enter,
  mouse or touch. Changing empties the box. The last way used is kept by the
  running program only. A PIN switched off, or not yet allowed after start-up,
  leaves the password with one sentence saying why; no PIN, only the password.
  The fingerprint reader goes on beside either.
- **The PIN opens by itself**, as on Windows: with as many characters typed as
  it has, it is tried once, without Enter (Enter still sends fewer). A wrong one
  is one try. `nexus-authd` keeps the length in the PIN's root-only file, written
  when the PIN is set, or for an older one at its next right try (until then
  Enter is needed), says it only in answer to `offer` and never logs it. Never
  for a password, while the PIN is off, or during the wait after mistakes (then
  Enter is needed). Keys pressed while it is checked are
  dropped, and the screen keeps the keyboard until nothing was typed for half a
  second, so typing past the end reaches neither desktop nor next field.
  A password typed into the PIN box goes after that many characters and is one
  wrong try.
  **The switch:** Settings, Sign-in options, "PIN opens without Enter", on
  unless switched off, and changing it takes the password. It is there because
  the length is given out: somebody who asks as that person or at the login
  screen learns how many characters to guess. Five tries against the 10,000 PINs
  of four digits are one chance in 2,000, so it is on by default; who would
  rather not tell switches it off, and then `offer` says only `ok`, so no screen
  learns the length and every PIN takes Enter.
- **How the way travels:** greetd and polkit cannot name a PAM service for each
  try, so a PIN is sent with byte 0x01 before it (a field takes no control
  character). `pam_nexus_pin` checks only what is so marked, so a password typed
  wrong costs no PIN try, and the mark makes a PIN typed in password mode, or a
  password in PIN mode, fail `pam_unix`. Only greetd's file has more than the
  PIN line, for the keyring. Without the module or `nexus-authd` the password
  works. A plain text prompt (`pkttyagent`) takes the password only.
- **What the login screen tells a stranger:** that an account has a PIN, or had
  one that is now off. Accepted, as Windows does the same: it needs somebody at
  the computer, who still has five tries at most, and after start-up no PIN at
  all unless the owner chose so. The greeter's user may ask `offer` and nothing
  else.
- The on-screen keyboard does not change to digits: whether a PIN is all digits
  is not kept, and keeping it would tell something about the PIN.
- **Fingerprint:** `fprintd`. Three misses: password or PIN only. Enrolment needs
  the password.
- **Face:** `nexus-faced`, hidden until there is a model; see
  [face-unlock.md](face-unlock.md).
- First sign-in after start-up asks for the password, because it opens the
  keyring. A setting allows PIN or finger there; the keyring then asks once when
  first needed ([why](#the-keyring-after-a-pin-or-a-face)).
- Wrong passwords: a growing wait (0, 0, 1, 2, 5, 10, then 30 s) shown as a
  countdown. Never a permanent lockout, which others could abuse. `nexus-comp`
  keeps the count, so ending the lock program does not reset it.
- As built: the fingerprint reader is used on the lock screen and in the password
  window, not yet at login (greetd holds one conversation at a time), and never
  by `sudo`. The longest password Debian can set is 511 bytes.
- Live system: signs in by itself and never locks by itself; Win+L says why.

## The keyring after a PIN or a face

Saved passwords (of Brave, for one) are in the GNOME keyring, which the login
password opens. A PIN or a face signs in without it, so `nexus-authd` hands it
over. At the login screen only: the lock screen, the password window and `sudo`
are as before.

**In memory, always on, for accounts with a PIN or a face.** When the password
was just proved right (sign-in, or a change in Settings), `nexus-authd` keeps
it: one for each account, in a locked page, never on disk. It is dropped when the
PIN is removed, after five wrong PINs, when it is no longer the account's
password, when the account is gone, and when the service or the computer stops.
An account without a PIN or a face has nothing kept. An update of NexusOS does
not restart the service; a restart of it only means that the keyring asks once.

**After a start-up there is nothing to hand over.** With "PIN right after
start-up" on, the first sign-in by PIN still asks for the keyring password once.
Keeping the password over a restart, sealed in the TPM behind the PIN, was
tried and left out. The PIN's hash is on the disk, and its secret comes from
`systemd-creds`; another system started on the same laptop can have both. It
would search a short PIN offline and then ask the TPM once, with the right value,
so the TPM's limit on guesses would protect nothing. This follows from the
design; it was not tried on real hardware.

**The login screen's PAM file** (written by `postinst`; a file the owner changed
is left alone):

```
auth    requisite    pam_nologin.so
auth    [success=1 default=ignore]    pam_nexus_face.so mark
auth    [success=ignore default=3]    pam_nexus_pin.so
auth    [success=ignore default=1]    pam_nexus_keyring.so keyring
auth    optional    pam_gnome_keyring.so
auth    sufficient    pam_permit.so
@include login
auth    optional    pam_nexus_pin.so reset
```

The numbers count lines, so nothing may be put between them.
`pam_gnome_keyring` is reached only after the `keyring` line put the password in
place of the PIN. Given a PIN it would make a new keyring with the PIN as its
password. The second module name is for a downgrade: an older package removes
`pam_nexus_keyring.so`, and the line is skipped.

**What somebody gets:**

| Who | What |
|---|---|
| A program of the user | Not the password: only root is given it. It reads an open keyring, as before |
| Somebody with a copy of the disk | Nothing new: the password is not written anywhere |
| Somebody at the computer who knows the PIN, or passes for the face, after the password was used once | Signs in, **and the keyring opens** |
| Somebody who has the computer, after a start | Nothing new: no password is held |
| Root | Has the password, from memory |

**The weak points, plainly:**

- The login password lies in the memory of a root process until that service or
  the computer stops.
- A PIN or a face now opens the saved passwords too, not only the desktop.
- **Not tried on a real computer.** The tests use Ubuntu's PAM and keyring in a
  container; greetd, the screen and the service's unit were not part of them.

## Lock screen

- Locks on Win+L, the menu, after a set idle time (default 5 minutes after the
  screen dims), on lid close and before sleep. In `settings.toml`, `[power]`:
  `dim_after_s = 300`, `lock_after_s = 300` (counted from the dimming),
  `screen_off_after_s = 600`; 0 means never.
- **Sleep:** we hold logind's delay inhibitor, lock, wait until every screen has
  shown the lock picture, then release it. Waking never shows the desktop.
- `nexus-comp` owns the locked state. If `nexus-lock` dies, screens stay covered
  and `nexus-comp` starts it again (at once, then with a growing wait). Nothing
  but a clean unlock from the current locker ends the state. A crash of
  `nexus-comp` ends the session, which leads to the login screen.
- While locked: no other surface is drawn or gets input; screenshots, screen
  casting, virtual keyboards, clipboard reading, hot corners and gestures are
  refused. Volume, brightness, media keys and screen power work.
- New screens are covered before their first picture.
- Notices show "3 new messages" without content; a setting shows the content.
- Emergency text console (Ctrl+Alt+F-keys) asks for a login as always.

### Two steps: the cover, then the password

Asked for on 24 December 2026.

**Cover.** The wallpaper, unblurred, and on it:

- the time, large, and the date; the weather beside the date;
- a card for the music that plays: picture, title, artist, previous, play or
  pause, next. No card when nothing plays;
- a bell with the number of notices since the screen locked, with the icons of
  the programs they came from; what they say only if the setting allows it;
- at the bottom right, always at the same place: network, battery,
  **accessibility**, **power**.

A click, a swipe up, or any key goes on. **A letter typed on the cover is
already the first letter of the password.** Buttons of the cover do their own
work and do not go on.

**Password.** The wallpaper blurs and dims, the clock moves up and gets smaller,
picture, name and field come up from below (220 ms, in step with the screen;
nothing moves with "reduce motion"). Field, PIN, fingerprint, eye, layout and
Caps Lock as before. Esc, or 30 s without a key, goes back to the cover and
wipes what was typed. A finger on the reader works on both.

The login screen after a start begins at the password, with the same corner of
buttons; it has no weather, music or notices. It chooses who signed in last from
a note of its own in `/var/lib/nexus/greeter`, where anybody may make files: a
note that is not the login screen's own, a link or a pipe is not read.

**The wallpaper is the graphics card's work.** Fading a full screen on the
processor took about 240 ms a picture at 1920 x 1080 on two cores. The lock and
login programs now hand `nexus-comp` the sharp and the blurred wallpaper once,
each as a subsurface below their window, and send one number as the fade goes on
(`wp_alpha_modifier_v1`, offered to these two programs only). The window itself
is see-through and holds the clock, the field and the buttons, drawn on the
processor as before: under 2 ms of its own time a picture there (numbers below),
and the first picture after the key is no slower. Where the window
manager does not offer it, the program draws the wallpaper itself.

- Under all of the lock screen `nexus-comp` paints its own opaque ground, so a
  missing picture, a dead program or a new screen shows plain colour, never the
  desktop.
- `tools/dev/smoke/fade.sh` checks, over a bright desktop: an ordinary program
  is not offered the fade (only where `wayland-info` is installed); pictures of
  the cover, early and midway in the move and of the password show nothing of
  the desktop; nor do pictures taken after `nexus-lock` is killed midway, and
  the screen stays locked.
- The code is `nexus-auth`, `ui/ground.rs`, and a hook in our copy of
  `iced_tiny_skia`. No wgpu and no OpenGL in these programs.

**Not proven** (26 December 2026):

- The aim is under 12 ms a picture on the i3-3220. **Not measured there.**
  Measured on a faster computer in a quick build, `docker run --cpus 2`,
  1920 x 1080, with the test's window manager drawing in software beside it:

  | a picture of the move | before | after |
  |---|---|---|
  | the program's own processor time, median / most | 259 / 267 ms | 1.8 / 3.9 ms |
  | elapsed, median / nine in ten / most | 259 / 266 / 268 ms | 2.9 / 33 / 71 ms |

  The slow tenth of the elapsed times is waiting for a processor. Whether a real
  graphics card removes it is not shown.
- Real graphics hardware, and the login screen on a real display.
- A screen plugged in while locked (the ground is painted for each screen, but
  no test adds one).
- The memory the pictures take in `nexus-comp`: not measured.

**Finger and face, shown.** Our own sign, made from the Power ring, above the
name; it tells the state in shape, movement and words, never by colour alone:

- *Looking for you* (face): the ring becomes an open eye that glances left and
  right, 1.2 s a round. *Touch the reader* (finger): the lines of a finger draw
  themselves inside the ring once, then rest.
- *Checking:* the ring's gap runs round once.
- *Yes:* the ring closes, the eye winks or the finger's lines fill, a tick, and
  "Hello, Asha"; then the screen opens. 350 ms in all, and the unlocking itself
  never waits for it: the desktop is ready behind the last frames.
- *No:* a short shake, "Not recognised, try again"; after three, the sign folds
  into the password field. For a face: "Not recognised" and a click tries again.
- *Cannot see:* "Too dark", "Come closer", "The camera is off" (not built: the
  face sign says "Not recognised").

It appears only when a reader or camera is set up and working. Searching stops
after 10 s and starts again with a key, a touch or a wake, so that neither the
camera nor the drawing runs all night: no frame is drawn while it rests. With
"reduce motion" the signs change without moving. The same sign is used on the
login screen, in the password window and when setting up in Settings.
The result comes from PAM alone; the picture only follows it.

**Power:** sleep, restart, shut down. Restart and shut down ask once more when
programs are open, because they would lose work.

**Accessibility:** on-screen keyboard, larger text, high contrast, less motion,
sticky keys. Only what works is listed. What is chosen here also holds in the
desktop of that person; on the login screen it holds for that screen.

**On-screen keyboard:** drawn by the lock program itself, inside its own window,
and typed straight into the locked buffer: no virtual-keyboard protocol, so no
other program can type or listen. It shows the current layout (Tamil too), has
Shift, symbols, backspace and Enter, keys of at least 44 px, works by mouse and
touch, and does not light up keys when "hide pressed keys" is on. The keyboard
for the whole desktop is a program of its own, later, with the same drawing.

**Safety.** The lock program stays off the network and opens no foreign picture:

- weather is what the shell stored last, with its age, none when older than 3 h;
- the shell reads the music's picture and leaves 256 x 256 raw pixels in the
  runtime directory (0600); the lock program checks the size and draws them;
- titles are cut at 80 characters, without line breaks or direction marks;
- the music buttons send play, pause, next and previous, nothing else;
- each of weather, music and notices has a switch in Settings, Privacy.

The rules of the locked state above stay as they are. Tests: every way from the
cover to the password with no key lost; all of the kill and screenshot tests on
both steps; a player with hostile titles and pictures; the on-screen keyboard
types a password with capitals and signs and the text is in no log; idle on the
cover draws one frame a minute, and none for the music's position.

- [Remote desktop](remote-desktop.md): somebody connected sees and uses the lock
  screen only, never the desktop behind it. The greeter is never shown remotely.

## Password window

- `nexus-ask` is started by `nexus-comp` over a private socket, and only that
  process may open the **secure prompt**: all screens dim, the window is centred
  on the active one, and keyboard and pointer go to nothing else. Screen capture,
  virtual keyboards and shortcuts other than Esc are off meanwhile. No other
  program can place anything above it.
- Shows: what will be done (polkit's text), the program that asks with its path
  and icon, the account used. "Details" shows the action id. A program's own
  words are marked as such and never replace ours.
- Password or PIN (as chosen above) goes to `polkit-agent-helper-1`, as in every polkit agent. The
  fingerprint reader is a second helper for the same request, opened with an empty
  answer (`/etc/pam.d/polkit-1`). PIN and finger count only once the password was
  used since start-up. Face, later, only when turned on for this.
- One prompt at a time, others wait. A cancelled program can ask again only after
  a second; three cancels in a row offer "Block for now".
- polkit's defaults stay. No rule of ours says yes without a password, except for
  the listed small things of the user at the screen (Wi-Fi, Bluetooth, power).
- `sudo` in the terminal keeps asking in the terminal.
- Over [remote desktop](remote-desktop.md) the picture is black and input is
  dropped while the password window is open: it is answered at the computer.

## Num Lock

`nexus-comp` switches it on when it starts, for the login screen and for the
desktop, with the key's light; a keyboard plugged in later gets the light too.
No notice shows, as no key was pressed. The key still switches it, and reading
the settings again leaves it as it is. Settings, Keyboard, "Num Lock on at
start" (`[keyboard] num_lock`, on when not said) switches this off. The login
screen belongs to nobody, so it always has it on.

A keyboard with the number block on its letter keys would type numbers. It
**cannot be known**: the keyboard does that itself when it sees the light, and
tells the system nothing. So it is left off only where it could matter and costs
nothing: a laptop (by the firmware's chassis type) whose own screen is narrower
than 335 mm (15.6 inch is 344), with no USB or Bluetooth keyboard. Such a laptop
has no number block of its own anyway. Not covered: a 15 inch laptop from before
about 2012 with that kind of keyboard (press Num Lock once; on the login screen
too). The rule is looked at once, at start: a keyboard plugged in later gets the
light as it is, and switches nothing; one unplugged later leaves Num Lock on.

**Not proven:** tried in a window only. The light (at start and on a keyboard
plugged in later, both only on a real console) and the laptop rule are checked
by reading the code and a unit test of the rule, not on real keyboards.

## Passwords in memory

Held in one fixed, `mlock`ed buffer, wiped after use; never in a `String` that
grows, never in logs, crash dumps (`PR_SET_DUMPABLE` 0) or IPC messages. The
field takes at most 512 bytes, shows dots, an eye button, the keyboard layout and
Caps Lock. Paste works in the password window, not on lock and login.

## Build order, each with its own commit

1. `nexus-auth` library and `nexus-lock` with the compositor's locked state.
2. `nexus-greeter`, handover from the splash and to the desktop; replaces `agreety`.
3. `nexus-ask` and the secure prompt.
4. `nexus-authd`, PIN module, fingerprint, set-up screens (used by Settings and
   the installer).
5. Face unlock.

## Tests that must exist

- Kill, stop and crash `nexus-lock` at every stage, 100 times: a screenshot of
  the real output never shows a desktop pixel.
- Lock with keys held down, during a drag, with a menu, fullscreen game,
  screen sharing or drag and drop open; plug in and remove screens while locked.
- Sleep and wake in QEMU: the first picture after waking is the lock screen.
- PAM helper that hangs, crashes, sends rubbish, exits 0 without a success: no
  unlock.
- PIN: counter survives power cut and service kill between try and answer; other
  users cannot read, set or test it; five wrong ones switch it off; a PIN typed
  as the password and a password typed as a PIN are refused without a try; the
  password works with `nexus-authd` stopped.
- Password text appears in no log, core file or IPC trace, and not in the memory
  of `nexus-lock` after unlock.
- Secure prompt: a hostile client cannot cover it, read it, type into it or take
  its focus; a second agent cannot register for the session.
- Real login in the ISO with right, wrong and empty passwords, Tamil and other
  keyboard layouts, 512-byte password; locked and expired accounts.
