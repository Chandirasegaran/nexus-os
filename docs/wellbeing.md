# Settings > Digital wellbeing

It helps, it does not judge: no scores, no streaks, nothing
that blames. Everything stays on this computer, in the person's own folder, and
is never sent anywhere. Off until it is turned on, with one click to delete all.

- **Today and this week:** time at the screen, by app and by hour, and how often it
  was unlocked. Counted by the window manager from the focused window; not while
  locked, asleep or idle for 2 minutes, but while a film plays. Private browser
  windows count as "Firefox" only, and no window titles or addresses are kept.
- **App limits:** for example 1 hour a day. A quiet notice 5 minutes before; then a
  page over the app with "5 more minutes", "Not today" and "Close". It never closes
  an app by itself, so no work is lost.
- **Focus:** 25, 50 minutes or until a time: do not disturb, chosen apps hidden from
  notices, a small clock in the top bar. A tile in quick settings.
- **Breaks:** "Look away for 20 seconds" every 20 minutes, "Stand up" every hour; not
  during calls, films, presentations or screen sharing.
- **Evening:** night light, grey picture and do not disturb from a chosen time.
- Kept for 4 weeks, or as chosen. Cost: no polling; events that exist already,
  written once a minute at most.

Not for watching other people: each account sees only itself. Rules for children
would be a separate matter with its own design.

## What is built

Parts not listed here are not shown anywhere.

### Time at the screen

Settings > Digital wellbeing: the switch (off at first), today and the last 7
days (time, unlocks, by hour, by day, by app), how long it is kept (1, 4 or 12
weeks) and "Delete all". The page reads the file when it is opened or changed,
so it can be up to a minute behind; it does not refresh by itself.

The window manager counts (`crates/nexus-comp/src/wellbeing.rs`); the data is
`crates/nexus-config/src/wellbeing.rs`.

- Time counts while unlocked and there was input in the last 2 minutes, or while
  a program keeps the screen on (the Wayland idle inhibitor: films, most video
  calls). It stops at the 2 minutes, not at the next event.
- It goes to the focused window's app. With no window focused it counts for the
  day and hour only.
- Only the app's id is kept. Browsers' "web app" windows name the site in that
  id, so they count as the browser. Ids that look like an address are dropped.
- `~/.local/share/nexus/wellbeing.toml`, mode 600. One write a minute at most,
  from a timer that runs only while there is something to write, and once when
  counting is switched off or the session ends.
- "Delete all" empties the file and notes when, so that what was counted before
  and not yet written does not come back.

Test: `tools/dev/smoke/wellbeing.sh` and the unit tests. Not tried: sleep and
resume, a change of time zone while running (hours may stay in the old zone
until the next sign-in), a real film.

### App limits

Under "App limits" on the same page, only while counting is on: each app with
a limit and the most used others (8 rows), from "No limit" to 4 hours a day.
An app can be given a limit once it has been used.

- The window manager decides (`Event::Limit`), the shell draws
  (`crates/nexus-shell/src/limit.rs`, surface `nexus-limit`).
- A notice when 5 minutes or less are left, once a day for each app. Then a
  page over the focused window of the app: "5 more minutes" (from now),
  "Not today" (no limit until tomorrow) and "Close" (the window's own close
  request, so an app can still ask about saving; the page stays away 1 minute).
- The keyboard goes to the page, not to the app. No button is chosen until Tab
  or an arrow is pressed, so that typing on does not press one.
- Never on a locked screen, beside the password window, or while the camera or
  microphone is in use. Time behind the page is not counted to the app.
- Only the focused window is covered. Another window of the same app is covered
  when it gets the focus. It is a help, not a lock: other programs of the same
  person could end it, or edit the file.

Test: `tools/dev/smoke/wellbeing-limit.sh` and unit tests. The rule for calls
is only unit tested; a real call has not been tried, nor a full-screen game or
film under the page, nor touch, nor two screens.

### Focus

A tile in quick settings (at the end of the usual list; a person who arranged their
own tiles adds it). Off, it opens a page: 25 minutes, 50 minutes or until a
time (`HH:MM`, tomorrow if that time has passed). On, a press ends it. It does
not need time counting.

- While it runs, messages do not pop up or sound, as with do not disturb; urgent
  ones still do. The top bar shows "Focus 24 min".
- Apps chosen on the page are also left out of the list until it ends. Then
  their messages (up to 50) appear. They are held in memory: a restart of the
  shell loses them.
- `[wellbeing] focus_until` and `focus_hide` in `settings.toml`. A time more
  than a day ahead counts as off. After sleep it ends at the next minute.
- The do not disturb switch itself is not changed.

Test: `tools/dev/smoke/wellbeing-focus.sh`. "Until a time" is not driven by
the test. Like the other pages of quick settings, the page is used with the
pointer or touch; the keyboard only ends a focus on the tile.

### Breaks

Two switches, both off at first, which work with or without time counting (and
keep nothing by themselves): "Look away every 20 minutes" and "Stand up every
hour".

- Time is time of use, by the same rules as above. Any stop (2 minutes without
  input, or a lock) starts the 20 minutes again; a stop of about 3 minutes
  more than that, or a lock that long, starts the hour again. So reading
  without touching anything for 2 minutes counts as a rest.
- The reminder is a message that goes after 20 seconds and is not kept. It is
  left out, not put off, while a film keeps the screen on, over a full-screen
  window, while camera or microphone is in use, or while the screen is shared
  or recorded. With do not disturb or focus it does not pop up.

Test: `tools/dev/smoke/wellbeing-breaks.sh` (seconds in place of minutes) and
unit tests. The rules for calls and screen sharing are not driven by a test.

### Evening

"Quiet and warm in the evening", off at first, from 22:00 to 07:00 unless
changed: the night light (at the warmth set for it) and do not disturb. Both
switches stay as the person left them. The night light tile can still turn the
warmth off until the evening is over. The shell does it, on its minute tick.

"Grey picture too", off at first and shown only while the evening is on, turns
the screens grey at the same times. The warmth stays on top of the grey.
Screenshots and recordings stay in colour. Ordinary screens get one pass of
their own (`hdr::render::Plain`); HDR screens, and screens showing HDR content,
do it in the pass they already end with. While grey, windows are not put on the
screen directly, which costs some power, and each screen keeps one extra picture
in graphics memory.

Test: `tools/dev/smoke/wellbeing-evening.sh` and unit tests. Turning the night
light off by hand during the evening is not driven by the test. Grey on HDR is
checked by a unit test of the shaders only, not on a real HDR screen.

### Cost, measured

In the test container with software rendering, 26 December 2026, with every part
on (the grey picture too) and 12 weeks of 30 apps kept. Not measured on a real
computer.

| | Off | On | Limit (`docs/PLAN.md`) |
|---|---|---|---|
| Shell, PSS | 25.0 MB | 25.1 MB, 27.4 MB with the limit page up | 60 MB |
| Settings on this page, PSS | 19.7 MB | 21.8 MB | 80 MB |
| Settings, first picture | 39 ms | 19 ms (a second start) | 300 ms |
| Window manager, PSS | 92.4 MB | 95.2 MB, 103.4 MB with the limit page up | none set |

The window manager's figure swings between 80 and 110 MB from one batch of runs
to the next, with and without wellbeing in the code, so read it only within one
row. At rest, three waits of 10 s for counting, breaks, evening, grey and focus
one at a time drew 0 to 2 pictures each, the same as with all of it off.
