# Joined windows, and dragging to a workspace

Both were in the approved prototype (`prototypes/desktop/project/Main.dc.html`:
`toggleJoin`, `rect`, `geo`, `dragWin`, `overWs`) and
are missing on the real desktop. The prototype decides how they look and feel.

## Joined windows

A button in the task bar (at the right end, as in the prototype) and Win+J join
the windows of this workspace: they share the whole space without overlapping.
The button again, "Separate windows", puts each back where it was.

- **Places:** 1 fills; 2 side by side; 3 is one left, two right; 4 is a grid; from
  5 on two left and the rest stacked right, with the space shared evenly.
- **No round button.** The user does not want the prototype's yellow ball: nothing
  is drawn over the windows. The gaps between them resize along one axis, and the
  place where gaps cross resizes both ways; only the pointer's shape and a thin
  accent line in the gap show it, while the pointer is there. Double click puts
  the middle back. By keyboard too (Win+Alt+arrow), and announced.
- **A title bar dragged onto another window** swaps the two; elsewhere it goes back.
- New windows join, closed and minimised ones leave, and the rest glide into place.
- Each workspace on each screen is joined or not by itself, and that is remembered,
  with its split. Settings can turn it on for new workspaces.
- Dialogs, fixed-size windows and picture in picture float above. A window that
  cannot become as small as its place gets its smallest size and the others give
  way; when even that cannot fit, it floats. Maximised and full screen cover all
  and come back to their place.
- One notice at the first use, as in the prototype, not every time.

### How it works

- `nexus-comp/src/join.rs`: `join()` is a pure function (work area, split, gap, smallest sizes to places), tested on random input. `rejoin()` runs after each event and moves only what is not where it belongs, so opening, closing, minimising, moving and screens coming and going need no code of their own.
- While a gap is dragged the clients are resized at most once per frame, and their last pictures are stretched into the new places meanwhile. Snapped windows' gaps work the same way.
- The shell has only the button (and "Join or separate windows" in the task bar's menu); the state comes to it as `joined` in the list of screens.
- What is remembered: `~/.local/state/nexusos/joined.json`, by screen and number of the workspace. An empty workspace goes away, so after signing in again it is mostly the first workspace of each screen that this brings back.
- Win+Left and Win+Right on a joined window change places with its neighbour.

Tried by `tools/dev/smoke/join.sh` (1920x1080, one to six windows, gaps, crossing, swap, minimise, maximise, full screen, a dialog, a window of one size and one with a large smallest size from GTK, sign in again, two screens of different scale, a screen turned off while joined). Frames while a gap is dragged to and fro with six windows, software rendering in a quick build, so the numbers only compare: median 7 to 9 ms; about one in eight takes 30 to 45 ms, when the clients' new pictures arrive.

Not tried: picture in picture, a screen's cable pulled on real hardware, touch on a gap or title bar, X11 windows, a graphics card.

## Dragging to a workspace

While a window is dragged by its title bar, the small maps of the workspaces come
down at the top middle: each shows its windows, this one has the outline, and the
last is an empty one, "New". The map under the pointer lights up; letting go moves
the window there, and holding still for 0.7 s switches to it with the window in
hand. The window turns see-through while it is over the maps, so that what is
below can be seen. The top edge still maximises beside the maps. Works by touch,
with several screens, and out of joined windows.

### How it works

- The compositor draws the strip (`nexus-comp/src/strip.rs`), under the top bar; the shell no longer brings its own maps down for a drag. The top bar's maps still take a drop when they are set to stay.
- Holding switches the screen to that workspace with the window in hand; holding on "New" makes the workspace first. A workspace left empty goes away as usual, so the numbers close up.
- A drop between two maps leaves the window where it is.

Tried by `tools/dev/smoke/drag-maps.sh` (drop on "New", hold on a map and on "New", top edge, out of joined windows, a finger sent as test input, a second screen), and looked at beside the prototype. Not tried: a real touch screen, sixteen workspaces (the maps get smaller; only the unit test), reduced motion.
