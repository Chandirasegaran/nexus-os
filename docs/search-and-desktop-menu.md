# Search panel and the desktop's menu

Asked for on 24 December 2026, after trying an image. The model is Windows 11's
newest search: a calm list above the field, growing out of the task bar.

## Search from the task bar

- The box in the task bar and Win+S open one panel, centred over the box, its
  lower edge 8 px above the bar. The **field is at the bottom**, one line high
  (the user found two lines too much like a text area), with an "Open" button
  at its right end (accent, names what Enter does: Open, Copy, Run, Search the web).
- **Before typing**, what was used last, newest first, at most 7 rows: files
  (`recently-used.xbel` and what Files opened), programs, settings pages, and
  one or two offers that fit now ("Turn on do not disturb", marked "Action").
  Two lines a row: name; when, a dot, kind ("25 minutes ago", "App",
  "PNG picture", "Settings"). Pictures show their thumbnail when one exists.
- The chosen row is raised and has a short accent bar at its left; at its right
  two buttons: "more" (open, open its folder, pin, copy path, remove from this
  list) and "open in a new window" where that means something.
- **While typing** the same rows show the results in the present order. The best
  one is at the top and chosen.
- Nothing used yet: programs that are pinned, and one line that says what can be
  typed here.
- **Private:** the list of what was used stays in the person's own files (mode
  600), follows "keep recent files" in Settings, Privacy, and is emptied there.
  Nothing is sent anywhere before "Search the web" is chosen.
- **Movement**, 180 ms or less, in step with the screen, from `nexus-motion`:
  the box in the task bar becomes the panel (grows up from it, rows follow
  within 60 ms), and goes back into it. While it is open the box shows three
  quiet dots. The height changes smoothly as results come. None of it with
  "reduce motion". First key counts at once, even during the movement. No frame
  is drawn when nothing moves.
- **Alt+Space** opens the centred search as it is today (like Spotlight), with
  the same recent rows before typing. Win+S and the box open the panel above.

## Menu of the desktop

Right click (or two fingers, or the menu key with no window in front) on empty
desktop opens at the pointer, kept whole on the screen:

- View: show or hide the desktop's widgets, where there are any
- Next wallpaper picture (when there is more than one), Change wallpaper
- Display settings, Personalize
- Open Files, Open in terminal (home folder)
- Refresh is not offered: nothing here needs it.

A press elsewhere, Esc or a left click closes it. The compositor tells the shell
("desktop-menu" with screen and place); nothing is shown while locked. Right
click on empty places of the top bar opens its settings, and on the Start button
the power menu (Win+X), as in Windows.

## Tests

Smoke scenario with keyboard and mouse: recents appear after opening a file and
a program, are gone after "remove", none with the privacy switch off; typing
during the movement loses no key; Enter opens the first; frames only while it
moves; the menu at all four corners and on the second screen; not while locked.
Pictures in dark and light. 30 openings: no growth of memory.
