#!/usr/bin/env bash
# Casting against a pretend Chromecast, DLNA television and Miracast screen on
# the container's own network. Needs x264enc (or openh264enc), hlssink2 and
# mpegtsmux (the image nexusos-feature-test).
source "$(dirname "$0")/lib.sh"

for e in hlssink2 mpegtsmux x264enc voaacenc avdec_h264; do
    gst-inspect-1.0 "$e" >/dev/null 2>&1 || {
        pass "skipped: no GStreamer element $e here"
        exit 0
    }
done

ip=$(ip -4 -o addr show scope global | awk '{sub(/\/.*/, "", $4); print $4; exit}')
[[ -n $ip ]] || { pass "skipped: no network in this container"; exit 0; }

# One pretend Chromecast at a time on this address: casting-screen.sh has one too.
exec 8>/tmp/smoke-casting.lock
flock -w 240 8 || fail "casting-screen.sh did not end"
export NEXUS_CAST_TEST=1 NEXUS_CAST_SINK=$ip
# The system bus is a private one with a pretend Avahi on it.
system=$(dbus-daemon --session --fork --print-address=1 --print-pid=1 8>&-)
export DBUS_SYSTEM_BUS_ADDRESS=$(head -n 1 <<<"$system")
system_pid=$(sed -n 2p <<<"$system")

listening() { ss -Hlntu | awk '{print $1, $5}' | sort; }
before=$(listening)

mkdir -p "$out/chromecast" "$out/dlna" "$out/miracast"
rm -f "$out"/{chromecast,dlna,miracast}/*
openssl req -x509 -newkey rsa:2048 -nodes -days 1 -subj /CN=pretend \
    -keyout "$XDG_RUNTIME_DIR/key.pem" -out "$XDG_RUNTIME_DIR/cert.pem" 2>/dev/null
movie="$XDG_RUNTIME_DIR/A film.mp4"
gst-launch-1.0 -q videotestsrc num-buffers=60 pattern=blue ! video/x-raw,width=320,height=240 ! \
    x264enc ! mp4mux ! filesink location="$movie"

pretend="$bin/examples/pretend"
"$pretend" avahi "$ip" >"$out/avahi.log" 2>&1 &
"$pretend" chromecast "$ip" "$out/chromecast" "$XDG_RUNTIME_DIR/cert.pem" "$XDG_RUNTIME_DIR/key.pem" >"$out/chromecast.log" 2>&1 &
"$pretend" dlna "$ip" "$out/dlna" >"$out/dlna.log" 2>&1 &
"$pretend" miracast "$ip" "$out/miracast" >"$out/miracast.log" 2>&1 &
sleep 1
"$bin/nexus-castd" >"$out/castd.log" 2>&1 &
castd=$!
for _ in $(seq 50); do
    busctl --user status org.nexusos.Cast1 >/dev/null 2>&1 && break
    sleep 0.1
done

python3 "$root/tools/dev/smoke/casting.py" "$out" "$movie" || {
    tail -n 20 "$out/castd.log"
    kill "$system_pid"
    fail "casting"
}
cmp "$movie" "$out/chromecast/file" 2>/dev/null || cmp "$movie" "$out/dlna/file" || fail "the file did not arrive whole"
pass "a file arrives whole"

# A picture out of a stream, and its colour in the middle.
red() { # stream png
    local raw="$XDG_RUNTIME_DIR/frames.rgb"
    # The sound is taken too: when it comes before the first picture and nobody
    # takes it, tsdemux gives up.
    timeout 30 gst-launch-1.0 -q filesrc location="$1" ! tsdemux name=d \
        d. ! queue ! aacparse ! fakesink async=false sync=false d. ! queue ! h264parse ! avdec_h264 ! \
        videoconvert ! tee name=t ! queue ! pngenc snapshot=true ! filesink location="$2" \
        t. ! queue ! videoscale ! videoconvert ! video/x-raw,format=RGB,width=320,height=240 ! \
        filesink location="$raw" || return 1
    # The middle of the first frame.
    python3 - "$raw" <<'NX_PY_END'
import sys
with open(sys.argv[1], "rb") as f:
    frame = f.read(320 * 240 * 3)
r, g, b = frame[(120 * 320 + 160) * 3:][:3]
sys.exit(0 if r > 180 and g < 80 and b < 80 else 1)
NX_PY_END
}
timeout 30 gst-launch-1.0 -q filesrc location="$out/chromecast/sound.ts" ! tsdemux ! aacparse ! \
    avdec_aac ! audioconvert ! audio/x-raw,format=S16LE ! filesink location="$XDG_RUNTIME_DIR/sound.raw" ||
    fail "the speaker's stream does not decode"
(($(stat -c %s "$XDG_RUNTIME_DIR/sound.raw") > 100000)) || fail "no sound in the speaker's stream"
pass "a speaker gets the sound"
red "$out/chromecast/live.ts" "$out/chromecast.png" || fail "no red picture in the Chromecast stream"
pass "the live stream in pieces holds the picture"
stream="$out/chromecast/stream.mkv"
timeout 30 gst-launch-1.0 -q filesrc location="$stream" ! matroskademux name=d \
    d. ! queue ! aacparse ! avdec_aac ! fakesink async=false sync=false d. ! queue ! h264parse ! avdec_h264 ! \
    videoconvert ! pngenc snapshot=true ! filesink location="$out/stream.png" || fail "the endless file does not decode"
(($(convert "$out/stream.png" -fuzz 25% -fill black +opaque '#f00' -fill white -opaque '#f00' \
    -format '%[fx:int(mean*1000)]' info:) > 900)) || fail "no red picture in the endless file"
pass "the endless file holds the picture"
red "$out/miracast/miracast.ts" "$out/miracast.png" || fail "no red picture over RTP"
pass "Miracast delivers the picture"

# The journal has what a fault on a real television needs, and no secret path.
for line in 'encoder x264enc, 1280x720' 'the player: PLAYING' 'the player: IDLE ERROR' 'the player: BUFFERING' \
    'the device fetched: .*piece' 'the device fetched: .*playlist' 'the device fetched: .*stream' 'trying application/vnd'; do
    grep -q "$line" "$out/castd.log" || fail "the journal lacks: $line"
done
! grep -qE 'http://|[0-9a-f]{32}' "$out/castd.log" || fail "the journal holds the secret address"
pass "the journal says what happened"

# The pretend devices still listen; the cast program must not.
castd_listens=$(ss -Hlntup | grep -c '"nexus-castd"' || true)
((castd_listens == 0)) || fail "nexus-castd still listens"
pass "nothing of ours listens afterwards"
kill "$castd" 2>/dev/null || true
kill $(jobs -p) 2>/dev/null || true
kill "$system_pid"
flock -u 8
