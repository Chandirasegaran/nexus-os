softbuffer 0.4.8 (MIT OR Apache-2.0) as published, with one change: Wayland
buffers are `Argb8888` instead of `Xrgb8888`, so that iced's software renderer
can draw transparent layer surfaces (`src/backends/wayland/buffer.rs`).
