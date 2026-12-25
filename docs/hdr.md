# HDR and 10-bit colour

## Using it

Settings > Display shows an **HDR** switch for a monitor that can do it, and
one sentence saying why not for one that cannot. It is off at first. Turning it
on asks "keep this?" and goes back by itself if not answered. **SDR brightness**
(80 to 480 nits, 203 at first) is how bright normal apps are while HDR is on.

The same in `~/.config/nexus/settings.toml`:

```toml
[monitors.DP-1]
hdr = true
sdr_nits = 203
```

A monitor that does not report HDR has no switch. With the switch off the
monitor is not touched: no mode set, the same buffers, the same pixels. Ten
bits a colour are used only while HDR is on; SDR stays at eight.

## What a monitor needs

- HDR with the PQ curve and BT.2020 RGB in its EDID.
- A driver with the connector properties `HDR_OUTPUT_METADATA`, `Colorspace`
  and `max bpc` (at least 10).
- A ten-bit scanout format and a half-float render target.

The login screen stays in SDR. Only the main graphics card is used, as for
everything else.

## How it works

With HDR off nothing changes: same shaders, same buffers. With HDR on the
screen is composed in linear light with BT.2020 primaries into a half-float
picture, where 1.0 is SDR white. A last pass writes the PQ signal with a little
dithering into the ten-bit buffer. Direct scanout is off meanwhile.

- sRGB content is decoded and follows the SDR brightness.
- PQ and extended linear content keeps its own brightness. PQ's reference white
  is not moved to the SDR brightness.
- The night light multiplies in linear light.
- Screenshots, screen sharing and recording get sRGB. Without HDR content SDR
  colours come through exactly; with it, everything above three quarters of SDR
  white is bent so the brightest HDR value lands on white.
- An SDR screen showing PQ, linear or wide-colour windows is composed the same
  way and brought down like a screenshot.

The monitor is told with a test-only atomic commit first; if it says no, the
screen stays in SDR. If ten-bit frames then fail twice, the monitor goes back
to eight-bit SDR by itself. SDR metadata is put back when HDR is switched off, when a
monitor is put out, before a console switch and on exit, and at start if a
monitor was left in HDR.

## For apps

Offered only while a screen is in HDR, so that with HDR off apps draw as they
always did (some, such as terminals, change how they draw when they see it).

`wp_color_management_v1` version 1: parametric descriptions with the curves
sRGB, gamma 2.2, PQ and extended linear, the primaries sRGB, BT.2020 and
Display P3, Windows scRGB, and the preferred description of each screen and
surface. No ICC files. `wp_color_representation_v1` is not offered: video
players convert YUV to RGB themselves.

## Limits

- **No HDR monitor has been tried.** The drawing is tested with pixels on the
  software GPU; the DRM properties, the ten-bit scanout and what a real monitor
  shows are unproven.
- Where the system takes the screens away without asking (another session
  started by logind), SDR metadata may not be restored.
- Surfaces inside popups and layer surfaces on an SDR screen do not switch it
  to the linear path; only windows do.
- A window closing is drawn from its last picture as sRGB.

## Code

`crates/nexus-comp/src/hdr/`: `edid.rs` (what the monitor says), `color.rs`
(the maths), `shaders.rs`, `render.rs` (the half-float picture), `head.rs` and
`kms.rs` (the graphics card), `protocol.rs`. Tests: `cargo test -p nexus-comp
hdr`, `tools/dev/smoke/hdr.sh`. `NEXUS_TEST_HDR=1` with `NEXUS_TEST_INPUT=1`
puts the nested screens in HDR (`=off` only lets them claim it).
