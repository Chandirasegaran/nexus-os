# Remote desktop on a large screen: FreeRDP (the library in Remmina) copies a
# long text, then moves the pointer for a minute while it types and scrolls. The
# same connection has to live through it.
# accounts
# shellcheck shell=bash
NEXUS_SMOKE_SCREEN=${NEXUS_REMOTE_SIZE:-2880x1800}x24
. "$(dirname "${BASH_SOURCE[0]}")/lib.sh"
. "$root/tools/dev/rdp-remoted.sh"

command -v xfreerdp3 >/dev/null || { echo "SKIP [$name]: no xfreerdp3"; exit 0; }
size=${NEXUS_SMOKE_SCREEN%x24}
width=${size%x*} height=${size#*x}
seconds=${NEXUS_REMOTE_SECONDS:-60}

start_remote_comp
# The screen's own pixels; `msg outputs` counts in scaled ones (NEXUS_SCALE).
pixels() {
    msg outputs | python3 -c 'import json,sys
o = json.load(sys.stdin)["outputs"][0]
print("%dx%d" % tuple(round(o["rect"][k] * o["scale"]) for k in ("w", "h")))'
}
near() { # a b: the same but for the rounding of a scale
    awk -v a="$1" -v b="$2" 'BEGIN { split(a, p, "x"); split(b, q, "x")
        exit !((p[1]-q[1])^2 <= 9 && (p[2]-q[2])^2 <= 9) }'
}
for _ in $(seq 20); do
    xdotool windowsize "$(xdotool search --name '^NexusOS$' | head -n 1)" "$width" "$height" 2>/dev/null || true
    sleep 0.5
    near "$(pixels)" "$size" && break
done
near "$(pixels)" "$size" || fail "the screen is not $size: $(msg outputs)"
start_shell
open_foot 1 -o colors.background=ff00ff --maximized -e sh -c \
    "stty -icanon min 1; cat -v >>$typed"
sleep 1
switch_on

free_display "${width}x$height"
# Arguments after the scenario's own, to try another client's settings.
read -ra extra <<<"${NEXUS_REMOTE_CLIENT:-}"
env DISPLAY="$viewer" "${NEXUS_XFREERDP:-xfreerdp3}" /v:127.0.0.1 /u:$rdp_user "/p:$rdp_password" /cert:ignore \
    /log-level:DEBUG "${extra[@]}" >"$out/free.log" 2>&1 &
free=$!
wait_for "$log" 'remote connection'
sleep 3
remoted=$(pgrep -P "$comp_pid" -f '^/usr/libexec/nexus-remoted')

# The pointer travels apart from the picture: over there it is a pointer of
# their own, with our shape, and the picture under it is bare.
shape() { DISPLAY=$viewer python3 -I "$root/tools/dev/smoke/remote-cursor.py"; }
bare() { # x y: nothing but the terminal's colour around there in their picture
    DISPLAY=$viewer import -window root "$out/under.png"
    [[ $(convert "$out/under.png" -crop "80x80+$(($1 - 40))+$(($2 - 40))" +repage \
        -format %c histogram:info:- | grep -c .) == 1 ]]
}
# Over the terminal, then over the bar at the top.
DISPLAY=$viewer xdotool mousemove $((width / 2)) $((height / 2))
sleep 2
bare $((width / 2)) $((height / 2)) || fail "the pointer is in the picture (under.png)"
over_text=$(shape)
DISPLAY=$viewer xdotool mousemove $((width / 2)) 10
sleep 2
over_bar=$(shape)
[[ $over_text != "$over_bar" ]] || fail "their pointer keeps one shape: $over_text"
pass "their pointer has our shapes, and is not in the picture"

# Moved with this computer's own mouse: it is drawn into their picture where it
# is, and theirs is hidden. When they move again, as before.
DISPLAY=$viewer xdotool mousemove $((width / 4)) $((height / 4))
sleep 1
before=$(shape)
xdotool mousemove $((width * 3 / 4)) $((height * 2 / 3))
sleep 2
! bare $((width * 3 / 4)) $((height * 2 / 3)) || fail "moved here, they do not see it (under.png)"
[[ $(shape) != "$before" ]] || fail "moved here, they keep a second pointer"
DISPLAY=$viewer xdotool mousemove $((width / 2)) $((height / 3))
sleep 2
bare $((width * 3 / 4)) $((height * 2 / 3)) || fail "moved there again, the old one stays (under.png)"
bare $((width / 2)) $((height / 3)) || fail "moved there again, it is still in the picture (under.png)"
[[ $(shape) == "$before" ]] || fail "moved there again, their pointer did not come back"
pass "moved here it shows in their picture, moved there it is theirs again"

# A long copy over there, as a log file is: more than is pasted here. It must
# not cost the connection (it did: ironrdp-svc ends it for a long message).
if command -v xclip >/dev/null; then
    head -c 300000 /dev/zero | tr '\0' a |
        DISPLAY=$viewer xclip -selection clipboard -i >/dev/null 2>&1
    sleep 3
    kill -0 "$free" 2>/dev/null || fail "a long copy ended the connection: $(tail -n 8 "$out/free.log")"
    ! grep -q 'remote connection ended' "$log" || fail "a long copy ended the connection"
else
    echo "NOTE [$name]: no xclip, the long copy is not tried"
fi

# As a mouse does it, a hundred and more times a second, over the whole screen
# and along its edges, with a click, keys and the wheel now and then.
moves() { # first step: 50 movements as xdotool takes them
    awk -v s="$1" -v w="$width" -v h="$height" 'BEGIN {
        for (i = s; i < s + 50; i++) {
            x = w / 2 + cos(i / 23) * w * 0.6; y = h / 2 + sin(i / 31) * h * 0.6
            x = x < 0 ? 0 : x > w - 1 ? w - 1 : x
            # Not onto the bottom bar, whose corner shows the desktop on a rest.
            y = y < 0 ? 0 : y > h - 200 ? h - 200 : y
            printf "mousemove %d %d\nsleep 0.008\n", x, y
        } }'
}
start=$SECONDS step=0
while ((SECONDS - start < seconds)); do
    kill -0 "$free" 2>/dev/null || fail "FreeRDP left after $((SECONDS - start)) s: $(tail -n 8 "$out/free.log")"
    moves "$step" | DISPLAY=$viewer xdotool -
    DISPLAY=$viewer xdotool mousemove $((width / 2)) $((height / 2)) click 1 type --delay 5 "m$step "
    DISPLAY=$viewer xdotool click 5 click 5 click 4
    step=$((step + 50))
done
kill -0 "$free" || fail "FreeRDP left: $(tail -n 8 "$out/free.log")"
[[ $(grep -c 'remote connection from=' "$log") == 1 ]] || fail "more than one sign-in: $(grep 'remote connection' "$log")"
! grep -q 'remote connection ended' "$log" || fail "the connection ended"
[[ $(pgrep -P "$comp_pid" -f '^/usr/libexec/nexus-remoted') == "$remoted" ]] || fail "nexus-remoted started again"
DISPLAY=$viewer xdotool type --delay 40 still-here
sleep 3
DISPLAY=$viewer import -window root "$out/freerdp.png"
wait_for "$typed" 'still-here'
sleep 2
DISPLAY=$viewer import -window root "$out/freerdp.png"
convert "$out/freerdp.png" -fill black +opaque '#FF00FF' -fill white -opaque '#FF00FF' \
    -format '%[fx:mean]' info: | awk '{ exit !($1 > 0.25) }' || fail "no picture at the end (freerdp.png)"
pass "the same connection lived through $seconds s of pointer movement at $size ($step moves)"
kill "$free" 2>/dev/null || true
stop_comp
