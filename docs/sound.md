# Sound

`crates/nexus-system/src/audio.rs` talks to `pipewire-pulse`;
`audio/routes.rs` is the part with the rules, and has the unit tests.

## The list of outputs and inputs

A card offers only the sinks of its active profile. So the list is made from the
**ports of every card, across all its profiles**, as GNOME does: HDMI on a
classic HDA card is another profile, and Speaker and Headphones of an SOF card
(UCM) are two profiles that exclude each other. Ports known to be unplugged are
left out; the one in use stays, so there is always a volume.

Choosing a line switches the card to the profile that has the port (one that
keeps the microphone or speaker in use, when there is one), waits for the sink,
sets the port and the default, and moves what is playing.

Names: Speaker, Headphones, HDMI: *name of the screen* (from its EDID, else
HDMI 1, 2, 3), Microphone. USB and Bluetooth devices keep their own name. The
card's name is a second line only when two lines would read the same.

## When something is plugged in or out

- Headphones, headsets and Bluetooth take over (a switch in the Sound flyout
  turns that off).
- A screen takes over only if it was chosen before for that screen, after the
  device now in use. Otherwise the sound stays where it was.
- Unplugging what plays goes back to what played before.

What was chosen is kept in `sound.json` in our state folder. For three seconds
after a plug event our pick is held against WirePlumber's own; after that any
program may change the default. WirePlumber itself is not configured: what we
set through it is what it remembers (default sink and card profile), so the two
agree.

## Not tried

HDMI: seen on a real i3 HDA computer with a television. Its answer named a sound
format our library did not know, and the whole list was gone, again after every
restart (0.1.1 before its release). `tools/dev/smoke/sound-tv.sh` pretends such a
television. No real jack or Bluetooth device; other cards only as unit test data.
