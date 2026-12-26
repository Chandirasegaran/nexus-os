# Weather

The app in `apps/nexus-weather` shows what the service in `crates/nexus-forecast`
fetched. It never goes online itself, except to search a place by name.

## The sky and its picture

- Behind the temperature is a still sky: a gradient for the weather and the hour,
  and hills. It is painted once for each size.
- On it plays one of ten animated SVG pictures of our own
  (`apps/nexus-weather/pictures`): clear and partly cloudy by day and night,
  cloudy, drizzle, rain, snow, thunder and fog. In a narrow window it is small,
  beside the temperature.
- `src/draw/play.rs` plays them. It knows the part of SVG animation (SMIL) that
  the pictures use: `animate` and `animateTransform` with `values`, `keyTimes`,
  `dur`, `begin` and endless repeating. `resvg` paints each picture.
- Up to 20 pictures a second, and never more than 6 % of one core: a slow PC gets
  fewer.
- It plays only while the window has the keyboard, so not when it is covered,
  minimised or hidden. Reduce motion and battery saver keep it still.
- The small drawings of hours and days, and the chart, do not move.

Measured on a fast PC (i5-14400): 6 % of a core for each of three pictures. Not
measured on a weak or real PC.
