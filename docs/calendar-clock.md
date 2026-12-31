# Calendar, Clock and reminders

- `crates/nexus-agenda`: `.ics` reading and writing (unknown lines are kept),
  repeat rules, events, alarms, and the `nexus-remind` program.
- Events: `$XDG_DATA_HOME/nexus/calendars/<calendar>/<uid>.ics`, one file per
  event with its changed repeats; a `colour` file per calendar.
- Clock: `$XDG_DATA_HOME/nexus/clock/clock.json`.
- `[calendar]` in `settings.toml`: `week_start`, `week_numbers` (set from the
  Calendar's own menu).
- `nexus-remind` is started by `nexus-remind.timer` shortly after sign-in and at
  the next due time, which it writes as a drop-in under
  `$XDG_RUNTIME_DIR/systemd/user/`. It stays only while a notification it sent
  is open, or an alarm is less than a minute away. Its memory is `$XDG_DATA_HOME/nexus/remind/state.json`.

## Alarms and sleep

- Alarms, running timers and snoozed ones wake a sleeping computer 30 s before
  they ring. Event reminders do not; what passed is said after waking.
- `nexus-remind` asks the system helper for the wake
  ([system-helper.md](system-helper.md#wake-for-an-alarm)) each time it runs,
  and remembers what it asked in `$XDG_RUNTIME_DIR/nexus-wake`. It is refused
  for a user who is not at the screen; an alarm changed then keeps the old wake.
- It rings with the screen locked. It does not ring on a computer that is
  switched off, or for somebody who has signed out. Waking from hibernation is
  up to the firmware and has not been tried.
- **Lid closed** (also in a bag): the computer wakes, and `nexus-remind` holds
  logind's `handle-lid-switch` lock from a minute before until the ringing ends
  (2 minutes at most), so that logind does not put it back to sleep first. Then
  logind does.
- **Lid open:** NexusOS does not sleep by itself when idle, so after an alarm
  that nobody answered the computer stays awake, locked, with the screen
  turning off as usual.
- Where the hardware clock cannot wake the computer, the Clock says so.
- Tried in unit tests and `tools/iso/alarm_test.py` (a virtual machine), not on
  a real laptop. The lid lock is not covered by either.

Not there: no online accounts, no public holidays. New timed events carry a
`TZID` without a `VTIMEZONE` block. Rules with hours, week numbers or year days
show their first time only and are left as written.
