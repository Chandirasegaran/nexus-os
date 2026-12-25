# Casting

Win+K, or the Cast tile in quick settings (add it with "Edit"), lists screens
and speakers nearby. One click starts; Stop is in the same panel and in the top
bar mark. Right-click a film, song or photo in Files and choose **Cast…**.

The work is done by `nexus-castd` (`/usr/libexec`), which D-Bus starts when the
list opens or Files offers a file, and which ends 60 s after the last list is
closed and the last cast is over. A feature that is not used costs no memory.

| Device | Found by | What works |
|---|---|---|
| Chromecast, Google TV | Avahi `_googlecast._tcp` | screen or window, files |
| Cast speakers, groups | same | all sound |
| DLNA televisions | SSDP | files |

**Switched off** (the code is there, nothing is listed): AirPlay speakers
(`discover::AIRPLAY`), which have no pretend receiver, and Miracast screens over
Wi-Fi Direct (`service::MIRACAST`), which only a real Wi-Fi card can show. The
Miracast talk itself (M1 to M7, picture over RTP) is tested against a pretend
screen.

**Showing this computer's screen is switched off** (`service::SCREEN`): a
Chromecast is listed for files only until the real screen, through the portal
and PipeWire, has been seen to arrive.

## Safety

- Only `nexus-shell` and `nexus-files` may start a cast; anybody may stop one.
  Starting is the yes. For the screen, the portal's picker asks which screen or
  window.
- Nothing listens until a cast starts. The web server serves exactly one file,
  or the pieces of one live stream, under a random 128-bit path, to the chosen
  device's address only, and ends with the cast.
- The firewall is opened by `nexus-system-helper` (`OpenPortFor`) for that one
  device. While the list is open, one UDP port is open to private networks for
  the answers of DLNA televisions.
- Everything read from the network has a size limit; no redirect is followed and
  no address other than the answering device's is fetched.
### The connection to a Chromecast is not proof of who answers

Cast devices present a certificate they made themselves, so there is nothing to
verify it against (only Google's own programs run Google's device check). The
connection is encrypted against somebody who only listens, but NexusOS cannot
tell a real Chromecast from another device on the same network that claims its
name. So:

- The only address ever connected to is the one of the device picked in the
  list, as the network announced it (Avahi). Anybody on that network can
  announce a device under any name: on a network you do not trust, do not cast.
- What such a device could get is what was chosen to be shown: the address of
  the one file or live stream. The web server answers that device's address
  only, under a random path, and serves nothing else.

## Packages

| Package | Needed for |
|---|---|
| `gstreamer1.0-plugins-ugly` | `x264enc`, the H.264 encoder where there is no encoder chip (`vah264enc` comes with `-plugins-bad`) |
| `gstreamer1.0-pipewire` | `pipewiresrc`, the picture of the screen share |
| `gstreamer1.0-plugins-bad` | `hlssink2`, `mpegtsmux`, `voaacenc` |
| `pulseaudio-utils` | `pactl`, for AirPlay speakers |

All are in Debian main. With their libraries the three new ones add about 5 MB
installed.

## Limits

- The screen goes to a Chromecast as a live stream in pieces of one second: a
  delay of several seconds. Fine for films and slides, not for games. Google's
  low-delay mirroring is not built.
- Without an encoder chip the picture is 720p.
- A file is sent as it is. One the television cannot decode does not play;
  nothing is converted.
- Not built: one app's sound, a new empty screen as a second monitor, being a
  wireless screen for others, Miracast over the normal network, asking first on
  public networks, choosing a smooth or fast mode, adapting to Wi-Fi speed.
- Chromecast, Cast speakers and DLNA have been tried against pretend receivers
  only; only real devices can show that they accept this.
- The screen and sound of the desktop (the portal, PipeWire) are not in the
  test, which sends a test picture and tone. The panel's clicks and "Cast…" in
  Files are not tested either.

## Tests

`tools/dev/smoke/casting.sh` runs `nexus-castd` against a pretend Chromecast,
DLNA television and Miracast screen (`crates/nexus-castd/examples/pretend.rs`)
and a pretend Avahi, checks that the file arrives whole, that the live stream
and the RTP stream decode to the right colour, and that nothing of ours listens
afterwards. It needs the GStreamer of the image `nexusos-feature-test`
(`NEXUS_IMAGE=nexusos-feature-test build/run.sh test ...`); in another image it
is skipped.
