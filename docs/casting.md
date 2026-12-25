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
| AirPlay speakers | Avahi `_raop._tcp` | all sound (PipeWire's `module-raop-discover`) |
| Miracast screens | Wi-Fi Direct (NetworkManager) | screen or window |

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
- A Cast device's certificate is self-made and is not checked, as with other
  programs that are not Google's. What goes over that connection is the address
  with the random path.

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
- Only real devices can show that televisions accept this: Chromecast, DLNA,
  AirPlay and Miracast have been tried against pretend receivers only, and
  Wi-Fi Direct not at all.

## Tests

`tools/dev/smoke/casting.sh` runs `nexus-castd` against a pretend Chromecast,
DLNA television and Miracast screen (`crates/nexus-castd/examples/pretend.rs`)
and a pretend Avahi, checks that the file arrives whole, that the live stream
and the RTP stream decode to the right colour, and that nothing of ours listens
afterwards. It needs the GStreamer of the image `nexusos-feature-test`.
