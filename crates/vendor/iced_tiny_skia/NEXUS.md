iced_tiny_skia 0.14.1 (MIT) as published, with one fix in `src/engine.rs`:
a quad's shadow is clipped to the region being redrawn. Without it each
partial redraw of a transparent surface paints the shadow over the panel again.

- `src/layer.rs`: a quad's damaged area includes its shadow.
- `src/raster.rs` and `src/engine.rs`: an opaque image drawn at its own size on
  whole pixels is copied row by row (`Pipeline::blit`), without the blend
  pipeline or a clip mask. The terminal's text rows depend on it for 60 frames a
  second.
- `src/lib.rs`: the region being redrawn is widened to whole pixels, or a
  fractional scale leaves lines of what was there before.
- `src/window/compositor.rs`: more than six damaged regions are redrawn as the
  one that holds them all (`joined`). Each region walks every layer and clears
  the window's clip mask; a scrolled list took half a second a frame.
- `src/window/compositor.rs`: `UNDER`, a hook that gets the Wayland surface of
  every window before it is shown. The lock and login screens hang their
  wallpaper under it, for the graphics card to fade (`nexus-auth`,
  `ui/ground.rs`).
