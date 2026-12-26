# Casting

Win+K, or the Cast tile in quick settings, lists screens and speakers nearby
(Settings > Bluetooth and devices > Casting lists them too, with what each can
do). One click starts; Stop is in the same panel and in the top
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

## Safety

- Only `nexus-shell` and `nexus-files` may start a cast; `nexus-settings` may
  only look for devices; anybody may stop one.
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

## A fault of 0.1.0

The daemon asked the bus who was calling without giving way while it waited, so
every `Open` and cast hung until it timed out: casting did nothing at all. The
tests skipped that question and did not see it; now they ask it too.

Checked on an installed 0.1.0 in a virtual machine with the fixed daemon: every
GStreamer element the pipelines name is installed (except `vah264enc`, which
needs an encoder chip, and `avenc_aac`, the second choice), Avahi runs, a
pretend Chromecast announced by Avahi is listed, and the firewall opens for the
televisions' answers.

## The video encoder

`vah264enc`, `vah264lpenc` (some newer Intel chips offer only this one),
`x264enc`, then `openh264enc`. Each gets the raw picture its own element says it
takes (the video chips NV12, not I420), and each is tried with a few test
pictures before it is used: one that cannot be linked or does not start is
passed over, and the journal says why. The person is never shown a GStreamer
text. That a real video chip encodes, and what bit rate `vah264lpenc` keeps,
only a real computer can show.

## The live stream to a Chromecast

On a real television (Google TV) 0.1.2's first build showed the title and then
loaded without end: it took the LOAD and did not play the pieces. So there are
two ways now, one after the other:

1. **One endless file**, Matroska with H.264 and AAC, as VLC sends it. A new
   connection begins with the file's head and the newest keyframe, at time 0:
   Chrome's engine, which these players are, showed nothing until its clock had
   come to the first picture. `pretend serve` gives the address of such a stream
   for a browser; Chrome plays it. A speaker
   gets AAC frames (`audio/aac`). It is given 12 s.
2. **Pieces (HLS)**, now with a list in front that names the codecs and the size,
   so that the player need not guess them. It is given 20 s.

When the device never fetched anything, the panel says so: "The device could not
reach this computer. Are both on the same network?" The journal says which way
it was and what was fetched.

The endless file has no delay of three pieces; how far behind a television is
with it has not been measured. About the pieces:


- HLS with MPEG-TS pieces of 2 s, H.264 and AAC-LC. LOAD says
  `hlsSegmentFormat: ts` and `hlsVideoSegmentFormat: mpeg2_ts`, and is sent once
  the playlist holds three pieces: a player starts three behind the newest
  (RFC 8216, 6.3.3). That is about 8 s from the click to the picture.
- There is always a picture and sound at a steady rate: a still screen is
  repeated, and what the computer plays is mixed over a silence. The sound card
  does not set the pace (it stands still when nothing plays). Without a sound
  output the screen is sent silently; a speaker cast says so instead.
- With a video chip that encodes, the chip also brings the screen to the
  television's size (`vapostproc`). The processor of a Yoga Slim 7 (14IMH9) took
  35 to 60 ms for each picture of its 2880x1800 screen, with a build running
  beside it: enough while nothing moves, not with a moving pointer.
- The endless file asks the encoder for a lower bit rate when more than about 2 s
  wait for the network, and for more again when nothing waits.
- A processor that cannot keep up sends fewer pictures a second.
- The panel says "Casting" only when the television says it plays. An error, or
  no picture for 20 s (also later, while buffering), ends the cast with a plain
  sentence.
- The journal of `nexus-castd` names the encoder, each state of the television's
  player, and how often it fetched the playlist and the pieces, with the HTTP
  status. Never the address: its path is the secret.

Google documents no number of pieces, no start position and no list of profiles
for this player, so these follow RFC 8216 and keep to H.264 up to level 4.1.
Whether a real television accepts it, only that television shows.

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

- The screen goes to a Chromecast as a live stream: a delay of some seconds (about 8 s in pieces). Fine for films and slides, not for games. Google's
  low-delay mirroring is not built.
- Without a working encoder chip the picture is 720p.
- A file is sent as it is. One the television cannot decode does not play;
  nothing is converted.
- Not built: one app's sound, a new empty screen as a second monitor, being a
  wireless screen for others, Miracast over the normal network, asking first on
  public networks, choosing a smooth or fast mode, adapting to Wi-Fi speed.
- Chromecast, Cast speakers and DLNA have been tried against pretend receivers
  only; only real devices can show that they accept this.
- "Cast…" in Files is not tested. The panel and the picker were clicked in a
  virtual machine, with the real firewall and Avahi and a pretend Chromecast in a
  network of its own.

## Tests

`tools/dev/smoke/casting.sh` runs `nexus-castd` against a pretend Chromecast,
DLNA television and Miracast screen (`crates/nexus-castd/examples/pretend.rs`)
and a pretend Avahi, checks that the file arrives whole, that the live stream
and the RTP stream decode to the right colour, and that nothing of ours listens
afterwards. It needs the GStreamer of the image `nexusos-feature-test`
(`NEXUS_IMAGE=nexusos-feature-test build/run.sh test ...`); in another image it
is skipped.

The pretend Chromecast takes a live stream only as the documents describe it:
the fields of LOAD, CORS, the playlist, each piece starting with a keyframe, the
profile and level, AAC-LC and no gaps in picture or sound. It can also fail or
stay buffering. `casting-screen.sh` casts the real screen (compositor, portal,
PipeWire) to it, with no sound output and with one that plays nothing, on two
processors.
