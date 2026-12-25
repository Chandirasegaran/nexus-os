#!/usr/bin/env bash
# A text notice is as wide as its words: the room right of the longest line is
# the 22 px there looks to be on the left, in light and dark.
source "$(dirname "$0")/lib.sh"
if ! python3 -c 'import dbusmock' 2>/dev/null || ! command -v pipewire wireplumber pactl >/dev/null; then
    echo "SKIP [$name]: no python3-dbusmock or PipeWire in this image"
    exit 0
fi
source "$(dirname "$0")/shell-quick.bash"
source "$(dirname "$0")/shell-status.bash"

# The pill in a shot of its surface, and the room right of its words.
room() { # shot, top of the surface, fill colour
    convert "$out/$1.png" -crop 460x96+410+"$2" +repage -depth 8 rgb:- | python3 -c '
import sys
data = sys.stdin.buffer.read()
W, H = 460, 96
fill = tuple(int(sys.argv[1][i:i+2], 16) for i in (0, 2, 4))
def px(x, y): return data[(y * W + x) * 3:(y * W + x) * 3 + 3]
def is_fill(x, y): return max(abs(a - b) for a, b in zip(px(x, y), fill)) <= 3
rows = [y for y in range(H) if sum(is_fill(x, y) for x in range(W)) > 80]
middle = (rows[0] + rows[-1]) // 2
xs = [x for x in range(W) if is_fill(x, middle)]
left, right = xs[0] - 1, xs[-1] + 2
ink = [x for y in range(middle - 17, middle + 18) for x in range(left + 56, right - 10)
       if max(abs(a - b) for a, b in zip(px(x, y), fill)) > 60]
print(right - (max(ink) + 1), right - left)
' "$3"
}
measure() { # name, top of the surface, words, command...
    local what="$1" top="$2" words="$3" before free wide
    shift 3
    before=$(gone_count)
    "$@" >/dev/null 2>&1
    sleep 0.9
    shot "pill-$theme-$what"
    [[ $(last_notice) == $words ]] || fail "$what: the notice said '$(last_notice)', wanted '$words'"
    read -r free wide <<<"$(room "pill-$theme-$what" "$top" "$fill")"
    echo "   $theme $what: $wide px wide, $free px free on the right"
    ((free >= 20 && free <= 24)) || fail "$theme $what: $free px right of the words"
    wait_gone "$before"
}

start_comp
start_shell
move 640 400
sleep 3
# Num Lock is on at start: off, so that it is seen to come on below.
xdotool key Num_Lock
sleep 2.2
# The bottom surface sits on the task bar, the top one under the top bar.
bottom=644 top=40
for theme in light dark; do
    dark=false fill=FBFCFA
    [[ $theme == dark ]] && dark=true fill=14211C
    printf '[appearance]\ndark = %s\n' "$dark" >"$XDG_CONFIG_HOME/nexus/settings.toml"
    sleep 1.5
    pactl load-module module-null-sink media.class=Audio/Source/Virtual sink_name="mic-$theme" \
        sink_properties=device.description=Microphone >/dev/null
    pactl set-default-source "mic-$theme"
    sleep 0.8
    measure mic "$bottom" "Microphone off" press XF86AudioMicMute
    measure caps "$bottom" "Caps Lock on" press Caps_Lock
    press Caps_Lock
    sleep 2.2
    measure num "$bottom" "Num Lock on" press Num_Lock
    press Num_Lock
    sleep 2.2
    measure airplane "$bottom" "Aeroplane mode on" msg action airplane-mode
    msg action airplane-mode >/dev/null
    sleep 2.5
    measure charger "$top" "Charging, 55%. 48 min to full" mock plug
    measure unplugged "$top" "On battery, 55%. 3 h 10 min left" mock unplug
done
pass "text notices are as wide as their words, light and dark"
