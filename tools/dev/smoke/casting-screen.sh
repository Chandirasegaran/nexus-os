#!/usr/bin/env bash
# Casting the screen the way a person does: the real portal and its picker,
# PipeWire's picture and the sound output, to the strict pretend Chromecast.
# Once with no sound output at all, once with one that plays nothing. Needs
# xdg-desktop-portal, PipeWire and x264enc (the image nexusos-feature-test).
source "$(dirname "$0")/lib.sh"

xdp=/usr/libexec/xdg-desktop-portal
if [[ ! -x $xdp ]] || ! command -v pipewire wireplumber pipewire-pulse gst-inspect-1.0 >/dev/null ||
    ! gst-inspect-1.0 x264enc >/dev/null 2>&1; then
    pass "skipped: no xdg-desktop-portal, PipeWire or x264enc here"
    exit 0
fi
ip=$(ip -4 -o addr show scope global | awk '{sub(/\/.*/, "", $4); print $4; exit}')
[[ -n $ip ]] || { pass "skipped: no network in this container"; exit 0; }
# One pretend Chromecast at a time on this address: casting.sh has one too.
exec 8>/tmp/smoke-casting.lock
flock -w 240 8 || fail "casting.sh did not end"

data="$root/crates/nexus-portal/data"
mkdir -p "$XDG_RUNTIME_DIR/portals" "$out/chromecast"
cp "$data/nexus.portal" "$data/nexusos-portals.conf" "$XDG_RUNTIME_DIR/portals/"
export XDG_CURRENT_DESKTOP=NexusOS XDG_DESKTOP_PORTAL_DIR="$XDG_RUNTIME_DIR/portals"
export NEXUS_CAST_TEST=portal NEXUS_CAST_SINK=$ip
system=$(dbus-daemon --session --fork --print-address=1 --print-pid=1 8>&-)
export DBUS_SYSTEM_BUS_ADDRESS=$(head -n 1 <<<"$system")
system_pid=$(sed -n 2p <<<"$system")

pipewire >"$out/pipewire.log" 2>&1 &
sleep 0.5
wireplumber >"$out/wireplumber.log" 2>&1 &
sleep 0.5

start_comp "" NEXUS_TEST_CAPTURE=0
env WAYLAND_DISPLAY="$sock" "$bin/nexus-portal" >"$out/portal.log" 2>&1 &
env WAYLAND_DISPLAY="$sock" "$xdp" >"$out/xdp.log" 2>&1 &
sleep 1.5
# A red window, to know the picture by.
open_foot 1 -o colors.background=ff0000

openssl req -x509 -newkey rsa:2048 -nodes -days 1 -subj /CN=pretend \
    -keyout "$XDG_RUNTIME_DIR/key.pem" -out "$XDG_RUNTIME_DIR/cert.pem" 2>/dev/null
pretend="$bin/examples/pretend"
"$pretend" avahi "$ip" >"$out/avahi.log" 2>&1 &
"$pretend" chromecast "$ip" "$out/chromecast" "$XDG_RUNTIME_DIR/cert.pem" "$XDG_RUNTIME_DIR/key.pem" >"$out/chromecast.log" 2>&1 &
sleep 1
# As on the old computer the report came from: two processors.
env WAYLAND_DISPLAY="$sock" taskset -c 0,1 "$bin/nexus-castd" >"$out/castd.log" 2>&1 &
castd=$!

cast() { gdbus call --session -d org.nexusos.Cast1 -o /org/nexusos/Cast1 -m "org.nexusos.Cast1.$1" "${@:2}"; }
state() { cast Status | cut -d"'" -f2; }
for _ in $(seq 50); do
    cast Status >/dev/null 2>&1 && break
    sleep 0.1
done
# The list stays open for as long as the program that asked stays on the bus.
python3 - <<'NX_PY_END' &
import dbus, time
bus = dbus.SessionBus()
cast = dbus.Interface(bus.get_object("org.nexusos.Cast1", "/org/nexusos/Cast1"), "org.nexusos.Cast1")
cast.Open()
ident = ""
for _ in range(100):
    found = [str(i) for i, _, kind in cast.List()[0] if str(kind) == "chromecast"]
    if found:
        ident = found[0]
        break
    time.sleep(0.2)
open("/tmp/smoke-casting-screen/device", "w").write(ident)
time.sleep(100)
NX_PY_END
wait_for "$XDG_RUNTIME_DIR/device" 'ca|Chrome|.'
device=$(cat "$XDG_RUNTIME_DIR/device")

windows_count() { msg windows | python3 -c 'import json,sys; print(len(json.load(sys.stdin)["windows"]))'; }
# share NAME [pieces]: cast, pick the screen, see it arrive, stop.
share() {
    rm -f "$out/chromecast"/{log,live.ts,stream.mkv}
    printf %s "${2:-}" >"$out/chromecast/mode"
    cast Screen "$device" >/dev/null
    expect "$1: the picker" 2 windows_count
    sleep 1.5
    shot "picker-$1"
    key Tab Tab Tab
    key Return
    local begun=$SECONDS
    for _ in $(seq 300); do
        case $(state) in casting) break ;; failed) fail "$1: $(cast Status)" ;; esac
        sleep 0.1
    done
    [[ $(state) == casting ]] || fail "$1: never cast: $(cast Status)"
    echo "$1: casting after about $((SECONDS - begun)) s" >>"$out/times"
    # A moving pointer changes the picture all the time: it must go on.
    local begun=$SECONDS x=100
    while ((SECONDS - begun < 8)); do
        x=$((x % 1100 + 7))
        move "$x" $((200 + x % 300))
        sleep 0.02
        [[ $(state) == casting ]] || fail "$1: a moving pointer ended it: $(cast Status) $(tail -n 5 "$out/castd.log")"
    done
    if [[ ${2:-} != pieces ]]; then
        grep -q '^stream$' "$out/chromecast/log" || fail "$1: $(cat "$out/chromecast/log")"
        cast Stop >/dev/null
        expect "$1: stopped" idle state
        cp "$out/chromecast/stream.mkv" "$out/$1.mkv"
        red_in "$1" "$1.mkv" matroskademux
        return
    fi
    grep -q '^picture and sound$' "$out/chromecast/log" || fail "$1: $(cat "$out/chromecast/log")"
    # Some way in, on a still screen, the pieces are still whole and on time.
    sleep 8
    python3 - "$(cat "$out/chromecast/url")" <<'NX_PY_END' || fail "$1: the stream stopped"
import sys, urllib.request
url = sys.argv[1]
def number():
    text = urllib.request.urlopen(url, timeout=5).read().decode()
    target = float(text.split("#EXT-X-TARGETDURATION:")[1].split()[0])
    lengths = [float(l.split(":")[1].rstrip(",")) for l in text.split() if l.startswith("#EXTINF:")]
    print("target", target, "longest piece", max(lengths))
    assert max(lengths) <= target, "a piece longer than the target"
    return int(text.split("#EXT-X-MEDIA-SEQUENCE:")[1].split()[0])
import time
a = number(); time.sleep(8); b = number()
print("pieces in 8 s:", b - a)
sys.exit(0 if 3 <= b - a <= 5 else 1)
NX_PY_END
    cast Stop >/dev/null
    expect "$1: stopped" idle state
    cp "$out/chromecast/live.ts" "$out/$1.ts"
    red_in "$1" "$1.ts" tsdemux
}
red_in() { # NAME FILE DEMUXER
    timeout 30 gst-launch-1.0 -q filesrc location="$out/$2" ! "$3" ! h264parse ! avdec_h264 ! \
        videoconvert ! pngenc snapshot=true ! filesink location="$out/$1.png" || fail "$1: does not decode"
    (($(convert "$out/$1.png" -fill black +opaque '#f00' -fuzz 25% -fill white -opaque '#f00' \
        -format '%[fx:int(mean*1000)]' info:) > 20)) || fail "$1: the screen is not in the picture"
    pass "$1: the screen arrives, $(tail -n 1 "$out/times")"
}

share no-sound-output pieces
grep -q 'no sound to listen to' "$out/castd.log" || fail "expected no sound output here"
# Without real-time rights: on a computer that gives them to every sound
# program (Pop!_OS), the kernel kills it at the limit the portal's rights bring.
mkdir -p "$XDG_CONFIG_HOME/pipewire"
sed 's/libpipewire-module-rt/libpipewire-module-none/' /usr/share/pipewire/pipewire-pulse.conf \
    >"$XDG_CONFIG_HOME/pipewire/pipewire-pulse.conf"
pipewire-pulse >"$out/pulse.log" 2>&1 &
sleep 1.5
pactl load-module module-null-sink >/dev/null
share silent-sound-output pieces
share endless
(($(grep -c 'no sound to listen to' "$out/castd.log") == 1)) || fail "the silent output was not used"
grep -q 'encoder x264enc, 1280x720' "$out/castd.log" || fail "the journal lacks the encoder"
! grep -qE 'http://|[0-9a-f]{32}' "$out/castd.log" || fail "the journal holds the secret address"
kill "$castd" "$system_pid" 2>/dev/null || true
flock -u 8
