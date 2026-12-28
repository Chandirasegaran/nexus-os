# Remote desktop on a large screen: FreeRDP (the library in Remmina) moves the
# pointer for a minute while it types and scrolls. The same connection has to
# live through it.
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
for _ in $(seq 20); do
    xdotool windowsize "$(xdotool search --name '^NexusOS$' | head -n 1)" "$width" "$height" 2>/dev/null || true
    sleep 0.5
    [[ $(msg outputs) == *"\"w\":$width,\"h\":$height"* ]] && break
done
[[ $(msg outputs) == *"\"w\":$width,\"h\":$height"* ]] || fail "the screen is not $size: $(msg outputs)"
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

# As a mouse does it, a hundred and more times a second, over the whole screen
# and along its edges, with a click, keys and the wheel now and then.
moves() { # first step: 50 movements as xdotool takes them
    awk -v s="$1" -v w="$width" -v h="$height" 'BEGIN {
        for (i = s; i < s + 50; i++) {
            x = w / 2 + cos(i / 23) * w * 0.6; y = h / 2 + sin(i / 31) * h * 0.6
            x = x < 0 ? 0 : x > w - 1 ? w - 1 : x; y = y < 0 ? 0 : y > h - 1 ? h - 1 : y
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
wait_for "$typed" 'still-here'
sleep 2
DISPLAY=$viewer import -window root "$out/freerdp.png"
convert "$out/freerdp.png" -fill black +opaque '#FF00FF' -fill white -opaque '#FF00FF' \
    -format '%[fx:mean]' info: | awk '{ exit !($1 > 0.25) }' || fail "no picture at the end (freerdp.png)"
pass "the same connection lived through $seconds s of pointer movement at $size ($step moves)"
kill "$free" 2>/dev/null || true
stop_comp
