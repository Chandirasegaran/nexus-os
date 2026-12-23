# What the desktop does around `nexus-splash`

`nexus-splash` draws the screen before the desktop and after it. This is what
`nexus-comp`, `nexus-shell`, `nexus-session` and Settings must do so that it
looks like one picture. None of it is done yet.

## Library

```toml
nexus-splash = { path = "../nexus-splash", default-features = false }
```

Without the `daemon` feature it needs only `tiny-skia` and `libc`.

| Item | Use |
|---|---|
| `colours::Colours::system()` | accent (dot), ring and background of this computer |
| `Colours::new(accent, Background)`, `Colours::soft()` | the same rules for a preview |
| `colours::Background::parse("follow"/"black"/"green"/"#RRGGBB")` | the four choices |
| `colours::follow(accent)` | the background that goes with an accent |
| `colours::ink(bg)`, `soft_ink(bg)`, `contrast(a, b)` | readable text, dark on light backgrounds, at least 4.5:1 |
| `colours::PAIRS` | the eight built-in accents |
| `mark::draw(pixmap, at, size, fraction, &colours, alpha)` | the ring at any fraction |
| `mark::SIZE`, `mark::scale_for(screen_height)` | the mark is `SIZE * scale` physical pixels, its corner at `(w - size) / 2`, rounded down |
| `progress::Spring` | the motion the splash uses (`omega` 7, or 14 to close) |

## nexus-comp: the start

1. `render/intro.rs` still uses `#153A30` and `frame-15.png`. Both are only
   right for the default colours. Use `Colours::system()` for `SPLASH`, and
   make `MARK` with `mark::draw(.., 1.0, ..)` at `SIZE * scale_for(h)`.
   `DRAWN_WIDTH` scales with it (158 per 192). Until then a computer with other
   colours, or a screen 1800 pixels high or more, shows a jump at the
   hand-over.
2. `backend/drm.rs` `take_over_from_splash` looks for `/run/plymouth/pid`. The
   splash writes that file only for this. Change it to
   `ipc::PID_FILE` (`/run/nexus-splash/pid`); then the splash can stop writing
   it, but keep it while systemd's console password agent needs it.

The rest of the hand-over is unchanged: write `nexus-display-wanted`, wait for
`/run/nexus-splash-released`, write `nexus-display-ready` after the first frame.

## Shutdown, restart and sign out: the part inside the session

`nexus-session` starts it (instead of calling `systemctl poweroff` or `reboot`
at once); `nexus-comp` or `nexus-shell` draws it on an overlay layer that covers
every screen and takes the keyboard.

1. Dim the desktop to `Colours::system().background` in 0.7 s; the ring appears
   full in the middle (`mark::draw`, fraction 1). Title 36 px weight 600 in
   `ring`, baseline 172 px below the centre; one live line 26 px in `soft()`,
   baseline 218 px below. All times the screen scale. Font Hanken Grotesk (Anek
   Tamil for Tamil).
2. Ask each app to close (`xdg_toplevel.close`, Xwayland `WM_DELETE_WINDOW`),
   one line each: "Closing Firefox". Remove a line only when the window is
   really gone.
3. An app that still has a window after 2 s, or opened a dialog: "Notes is
   waiting for an answer", with **Cancel**, **Go back to it** and **Close
   anyway**. Never close by force without that click. The one exception is a
   shutdown at critical battery level.
4. Drain the ring from 1 towards 0.5 by the share of windows closed. Before
   ending, write the share drained (for example `0.5`) to
   `$XDG_RUNTIME_DIR/nexus-shutdown`. The shutdown screen starts its ring
   there and shows its title without fading it in. Without the file it starts
   with a full ring.
5. Call logind (`PowerOff`/`Reboot`) and keep drawing the last picture.
   `nexus-splash-end.service` holds the session and the greeter back until the
   shutdown screen is up; the splash switches to a free VT, which pauses the
   compositor. It must do what it does today on a VT switch: stop drawing, and
   not clear or switch off the outputs. No message is needed. Sign out does not
   go through this.
6. Cancel: fade the overlay out and delete the file.

Sign out uses steps 1 to 3 with the title "Signing out", then ends the session.

## Settings

When the accent or the background choice changes, call on the system bus:

```
org.nexusos.Splash1  /org/nexusos/Splash1  org.nexusos.Splash1
  SetColours(s accent "#RRGGBB", s background "follow"|"black"|"green"|"#RRGGBB")
  GetColours() -> (s accent, s ring, s background)
```

Polkit allows the active local user without a password. More than one change a
second is refused (`org.freedesktop.DBus.Error.LimitsExceeded`). The service
writes `/var/lib/nexus/splash.conf` and `/boot/nexus-splash.img`.

## Updates

Run `nexus-splash --updates` as root and write `number total` lines to it, one
for each step; it ends at end of input.

## Before the splash: GRUB and the start-up file

- The initramfs holds no graphics, network, Bluetooth or sound drivers or
  their firmware (`etc/initramfs-tools/hooks/zz-nexus-slim`); about 49 MB
  instead of 218 MB. The splash draws on the firmware's framebuffer until the
  real driver loads from the disk.
- GRUB: a start without a choice is one still picture (`boot.png`, stretched;
  on an installed system made at the screen's own size with the mark, on the
  live image the colour alone) and a 1 s wait in which Esc opens the menu.
  `clear` after `background_image` is what draws the screen. Debian's
  `10_linux` is diverted so that its "Loading Linux" lines do not show.
- On a BIOS computer Debian's GRUB prints "Welcome to GRUB!" before anything
  can be drawn.
- Not done: the installed system's login screen is still the text prompt of
  `agreety`; `nexus-greeter` is not written.
- Checks: `tools/iso/test-splash.sh chain`.
