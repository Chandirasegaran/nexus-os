# Weather

The app in `apps/nexus-weather` shows what the service in `crates/nexus-forecast`
fetched. It never goes online itself, except to search a place by name.

## The sky

It is painted on the CPU (`src/draw/sky.rs`), so it has to be cheap:

- What never moves (colours, stars, sun, moon, fog, shade, hills) is one opaque
  picture, painted when the sky or the size changes and copied after that.
- Clouds, rain, snow and lightning are small pictures moved over it.
- The small weather drawings and the chart do not move, and keep what they
  painted, so a frame of the sky paints nothing else again.
- 15 pictures a second with rain or snow, 8 with clouds, none for a clear sky.
- It moves only while the window has the keyboard, so not when it is covered,
  minimised or hidden. Reduce motion and battery saver keep it still.
- It aims at 4 % of one core: a PC that needs longer for a picture gets fewer,
  and below about two a second the sky stands still. It looks again every five
  seconds, so it moves by itself once the PC is less busy.

Measured on a fast PC (i5-14400), 640 px wide test window: 0.3 % of a core for
a clear sky, 1 % with clouds, 4.4 % with rain. Before: 87 to 96 %. Not measured
on a weak or real PC.
