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
  is open. Its memory is `$XDG_DATA_HOME/nexus/remind/state.json`.

Not there: it does not wake a sleeping computer (what passed is said after
waking), no online accounts, no public holidays. New timed events carry a
`TZID` without a `VTIMEZONE` block. Rules with hours, week numbers or year days
show their first time only and are left as written.
