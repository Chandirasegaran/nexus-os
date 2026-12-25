#!/usr/bin/env bash
# A television on HDMI that decodes Dolby TrueHD or DTS-HD: it is in the list, and
# the list lives. docs/sound.md.
# The television is ALSA's null device under the name "hdmi".
source "$(dirname "$0")/lib.sh"
if ! command -v pipewire wireplumber pipewire-pulse pactl pw-cli >/dev/null; then
    echo "SKIP [$name]: no PipeWire in this image"
    exit 0
fi
demo="${CARGO_TARGET_DIR:-target}/release/nexus-system-demo"
[[ -x $demo ]] || demo="${CARGO_TARGET_DIR:-target}/debug/nexus-system-demo"
export HOME="$out/home" XDG_RUNTIME_DIR="$out/run"
rm -rf "$HOME" "$XDG_RUNTIME_DIR"
mkdir -p "$HOME" "$XDG_RUNTIME_DIR"
chmod 700 "$XDG_RUNTIME_DIR"
printf 'pcm.!hdmi { type null }\n' >"$HOME/.asoundrc"

tv() { # file codecs
    dbus-run-session -- bash -c '
        pipewire & sleep 0.7
        wireplumber & pipewire-pulse & sleep 1.5
        pw-cli -m create-node adapter "{ factory.name=api.alsa.pcm.sink node.name=tv node.description=MiTV
            media.class=Audio/Sink api.alsa.path=hdmi object.linger=true iec958.codecs=\"$2\" }" >/dev/null &
        for _ in $(seq 40); do pactl list sinks 2>/dev/null | grep -q "Name: tv" && break; sleep 0.1; done
        pactl list sinks >"$1.sinks"
        (sleep 2) | timeout 5 "$3" audio >"$1.json"
        kill $(jobs -p)' _ "$out/$1" "$2" "$demo" 2>"$out/$1.log" || true
    grep -q "$3" "$out/$1.sinks" || fail "$1: the pretend television does not say $3"
    grep '"available":true' "$out/$1.json" | grep -q '"description":"MiTV"' || {
        grep 'nexus-system' "$out/$1.log" | sort -u
        fail "$1: the television is not in the list"
    }
}
tv plain '[ PCM AC3 ]' ac3
tv truehd '[ PCM AC3 TrueHD ]' truehd
tv dtshd '[ PCM DTS DTS-HD ]' dtshd
pass "televisions with plain, Dolby TrueHD and DTS-HD sound"
