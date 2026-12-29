# Third-party code

## Fonts

`assets/fonts/hanken-grotesk` (Hanken Grotesk), `assets/fonts/anek-tamil` (Anek
Tamil) and `assets/fonts/spline-sans-mono` (Spline Sans Mono) come from https://github.com/google/fonts, unmodified, under
the SIL Open Font License 1.1. Each directory holds its `OFL.txt`.

## Smithay (smallvil and anvil examples)

The event loop setup, initial configure handling, popup unconstraining and grabs,
Xwayland window management and selection bridging, protocol handler set-up, and
the screen and input backend (`backend/drm.rs`, after anvil's `udev.rs`) in
`crates/nexus-comp` follow the patterns of the Smithay example compositors,
https://github.com/Smithay/smithay, under the MIT licence:

```text
MIT License

Copyright (c) 2017 Victor Berger and Victoria Brekenfeld

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.
```

## Changed copies in `crates/vendor`

- `iced_tiny_skia` 0.14.1, MIT, from https://github.com/iced-rs/iced
- `softbuffer` 0.4.8, MIT or Apache-2.0, from https://github.com/rust-windowing/softbuffer

Each folder holds its licence, and `NEXUS.md` lists what we changed.

## nexus-terminal

Terminal emulation by `alacritty_terminal` (Apache-2.0). The colour palettes
Solarized, Gruvbox, Nord, Dracula and Catppuccin are under the MIT licence;
Tango is in the public domain. No code of a GPL terminal was used.

## Calculator numbers

`num-bigint`, `num-integer` and `num-traits` (the rust-num project,
https://github.com/rust-num), unmodified from crates.io, under MIT or
Apache-2.0. `shell-core` uses them for exact sums.

## Face unlock

The two models, used unchanged, from OpenCV Zoo
(https://github.com/opencv/opencv_zoo). They are not in git; a build takes them
with `tools/models/face.sh`, and the package holds them in
`/usr/share/nexus/face` with their licence texts, which are in `tools/models/`:

- YuNet `face_detection_yunet_2023mar.onnx`, MIT, Copyright (c) 2020 Shiqi Yu
- SFace `face_recognition_sface_2021dec.onnx`, Apache-2.0

They are run by `tract` (`tract-onnx` 0.23.12, MIT or Apache-2.0,
https://github.com/sonos/tract) in `nexus-faced` alone. What came into
`Cargo.lock` with it, unmodified from crates.io: Apache-2.0 (`borsh-derive`,
`minijinja`, `prost`, `prost-derive`), MIT (`derive-new`, `metrics`,
`nom-language`), MIT or Unlicense (`same-file`, `walkdir`), and MIT or
Apache-2.0 (`anymap3`, also BlueOak-1.0.0; `bit-set`, `bit-vec`, `downcast-rs`,
`dyn-clone`, `dyn-hash`, `erased-serde`, `inventory`, `itertools`, `maplit`,
`matrixmultiply`, `ndarray`, `num-complex`, `primal-check`, `rand_distr`,
`rapidhash`, `rawpointer`, `rustfft`, `strength_reduce`, `string-interner`,
`tract-*`, `transpose`, `typeid`, `xattr`).

## Time zones

The Calendar, Clock and reminders use the `chrono-tz` crate (MIT or
Apache-2.0), which holds the IANA time zone database (public domain), and
`iana-time-zone` (MIT or Apache-2.0) to learn the computer's zone.

## Backup

`nexus-backup` runs [restic](https://restic.net) (BSD-2-Clause), installed as
Debian's package, as a separate program. None of its code is in ours.
