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

## How others do it

Read from source on 2026-12-25; "cannot tell" is said where it is so.
Ubuntu 26.04 is GNOME 50 ([release](https://ubuntuhandbook.org/index.php/2026/03/gnome-50-released/)).

| | GNOME 50 (Mutter) | KWin 6.6 | NexusOS |
|---|---|---|---|
| `wp_color_management_v1` | version 2; parametric, ICC, set primaries, power curves, luminances ([source](https://gitlab.gnome.org/GNOME/mutter/-/blob/gnome-50/src/wayland/meta-wayland-color-management.c)) | parametric, mastering primaries, extended target, scRGB; no plain sRGB curve ([source](https://invent.kde.org/plasma/kwin/-/blob/Plasma/6.6/src/wayland/colormanagement_v1.cpp)) | version 1, only while a screen is in HDR |
| `wp_color_representation_v1` | version 1 ([source](https://gitlab.gnome.org/GNOME/mutter/-/blob/gnome-50/src/wayland/meta-wayland-color-representation.c)) | yes ([source](https://invent.kde.org/plasma/kwin/-/blob/Plasma/6.6/src/wayland/colorrepresentation_v1.cpp)) | not offered |
| SDR curve | gamma 2.2, also for a client that says "sRGB" in version 1 | gamma 2.2 ([source](https://invent.kde.org/plasma/kwin/-/blob/Plasma/6.6/src/backends/drm/drm_output.cpp)) | gamma 2.2 (was the piecewise curve) |
| SDR white | PQ reference 203 nits, times the brightness slider | a set value times the brightness | 203 nits, slider |
| Metadata | BT.2020 primaries, no luminances ([source](https://gitlab.gnome.org/GNOME/mutter/-/blob/gnome-50/src/backends/meta-output.c)) | the screen's primaries; luminances from the EDID, 0 if unsaid ([source](https://invent.kde.org/plasma/kwin/-/blob/Plasma/6.6/src/backends/drm/drm_pipeline.cpp)) | the screen's primaries and EDID luminances, 0 if unsaid |
| Signal | BT.2020 RGB; max bpc and RGB range are settings of their own | BT.2020 RGB, max bpc automatic | BT.2020 RGB, at least 10 bpc, range left to the driver |

SDR apps keep their look in both because they are decoded with the curve a
monitor really has (2.2) and converted from BT.709 to BT.2020, so they are not
stretched into the wide gamut.

**Firefox** (release 162, the one we ship) can do HDR video on Linux, but it is
off. It needs all of
([GfxInfo](https://github.com/mozilla-firefox/firefox/blob/release/widget/gtk/GfxInfo.cpp),
[media query](https://github.com/mozilla-firefox/firefox/blob/release/layout/style/nsMediaFeatures.cpp)):
the preference `gfx.color_management.hdr` (off by default on Linux),
colour management with BT.2020 and PQ, fractional scale, and a screen whose
preferred description has a peak above its reference white. It looks once, at
its start. `video-dynamic-range: high` then turns true; `dynamic-range` stays
`standard`. The video goes as a YUV subsurface (P010) with a PQ description, and
with its matrix only if `wp_color_representation_v1` is there. The
[Arch wiki](https://wiki.archlinux.org/title/HDR) calls it experimental; there
are reports of crashes with some videos (Jay
[#1307](https://github.com/mahkoh/jay/issues/1307), a
[KWin report](http://www.mail-archive.com/kde-bugs-dist@kde.org/msg1205642.html)).

**Chrome/Chromium** turns its Wayland colour management on by default
([source](https://chromium.googlesource.com/chromium/src/+/main/ui/ozone/platform/wayland/host/wayland_wp_color_manager.cc),
[report](https://linuxiac.com/hdr-video-playback-lands-in-chromium-on-wayland/)).
We do not ship it and have not tried it.

Cannot tell from the sources: which of these checks YouTube itself makes, and
whether old Intel graphics (i3-3220, no 10-bit video decoding) plays HDR video
fast enough with the processor.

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

- sRGB content is decoded with gamma 2.2, which is what the monitor did with it
  in SDR, and follows the SDR brightness.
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
surface. No ICC files. `wp_color_representation_v1` is not offered. The graphics
driver turns a YUV buffer into RGB as if it were BT.601; for a video that says it
is BT.2020 (or BT.709 with another curve) one matrix puts that right. It takes
the limited range, which video nearly always has.

## HDR video in the browser

Firefox, as shipped: `/etc/firefox/policies/policies.json` sets
`gfx.color_management.hdr` (a default, so `about:config` can turn it off).
Firefox looks for HDR only when it starts, so **restart it after switching HDR
on or off**. On a screen without HDR the preference changes nothing. To check:
a video's "Stats for nerds" on YouTube shows `bt2020` and `smpte2084` under
"Color".

## Limits

- The drawing is tested with pixels on the software GPU. The switch works on one
  real television; what the ten-bit signal looks like there is not measured.
- In screenshots of an HDR screen a channel that should be 0 in a strong colour
  may come out as 3 or 4: the rounding of half floats, seen through the 2.2
  curve. The screen itself is not affected.
- **HDR video in a real Firefox is untried**, and so is the YUV matrix: the test
  container has no hardware video buffers. Without 10-bit video decoding (older
  than about 2016) the processor decodes, which may be too slow at 4K.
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
