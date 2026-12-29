# Workspace view

The workspace view shows every window of the workspace as a picture with
its name, and the workspaces as little pictures along the top.

With few windows, everything fits at once, as before. With many, the
pictures stay large enough to recognise — about 200 pixels wide or more,
unless the window itself is smaller — and the view scrolls up and down
instead of shrinking them. The workspace pictures stay at the top. The
next row is cut off at the edge, which shows there is more that way.

Scrolling works with the mouse wheel, two fingers on the touchpad, one
finger dragged on the empty part of the view, the arrow keys, and Page
Up and Page Down. The arrow keys and Tab choose a window, shown with a
ring until the mouse moves; choosing one scrolls it into view, and Enter opens it. The view
opens where the window in front can be seen, already chosen. A window
can still be dragged to a workspace at the top from any scrolled place.
What is seen is what is clicked: pictures scrolled out of view are cut
at the edge of the grid and cannot be clicked through the strip or the
task bar.

While Start, search or another panel is open over it, the keyboard is
that panel's, and so is the wheel above it.

A window that hangs over the edge of the screen is cut at the edge of
its workspace picture along the top, so it is not drawn onto the next
workspace or the new-workspace button.

Not yet tried on real touch hardware. Layout, scrolling and cutting have
unit tests in `crates/nexus-comp/src/layout.rs`; `tools/dev/smoke/overview-scroll.sh`
tries the keys, the wheel and Start over the view on the real desktop.
