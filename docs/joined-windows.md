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

## Dragging to a workspace

While a window is dragged by its title bar, the small maps of the workspaces come
down at the top middle: each shows its windows, this one has the outline, and the
last is an empty one, "New". The map under the pointer lights up; letting go moves
the window there, and holding still for 0.7 s switches to it with the window in
hand. The window turns see-through while it is over the maps, so that what is
below can be seen. The top edge still maximises beside the maps. Works by touch,
with several screens, and out of joined windows.
