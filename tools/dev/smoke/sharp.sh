#!/usr/bin/env bash
# At 125 % a window is shown pixel for pixel wherever it stands: a client's hard
# edges must not turn grey. docs/PLAN.md, screens.
source "$(dirname "$0")/lib.sh"

for scale in 1.25 1.5 1.75; do
    start_comp "at-$scale" "NEXUS_SCALE=$scale"
    WAYLAND_DISPLAY=$sock foot -W 50x14 -o cursor.blink=no -o colors.background=000000 -o colors.foreground=ffffff \
        -o colors-dark.background=000000 -o colors-dark.foreground=ffffff \
        python3 -c 'import sys,time
sys.stdout.write("\x1b[?25l" + "\u2588 " * 2000); sys.stdout.flush(); time.sleep(99)' >"$out/foot.log" 2>&1 &
    wait_for "$log" 'window opened id=1 '
    sleep 1
    worst=0
    for step in 0 21 22 23 24 26; do
        read -r x y w h <<<"$(rect 1)"
        read -r px py cx cy cw ch <<<"$(python3 -c '
import sys
x, y, w, h, s = map(float, sys.argv[1:])
print(int((x + 90) * s), int((y + 18) * s), int((x + 60) * s), int((y + 90) * s), int((w - 160) * s), int((h - 170) * s))' "$x" "$y" "$w" "$h" "$scale")"
        ((step == 0)) || drag "$px" "$py" $((px + step)) $((py + step))
        move 640 790
        sleep 0.4
        read -r x y w h <<<"$(rect 1)"
        shot "s$scale-$x-$y"
        grey=$(convert "$out/s$scale-$x-$y.png" \
            -crop "${cw}x${ch}+$cx+$cy" +repage -colorspace Gray -format '%c' histogram:info: |
            python3 -c '
import re, sys
n = [(int(m[1]), int(m[2], 16)) for m in re.finditer(r"(\d+):.*#(\w\w)", sys.stdin.read())]
print(sum(c for c, v in n if 16 < v < 239) * 1000 // max(1, sum(c for c, v in n)))')
        echo "scale $scale at $x,$y size ${w}x$h: $grey/1000 grey"
        ((grey > worst)) && worst=$grey
    done
    stop_comp
    ((worst <= 2)) || soft="${soft:-} $scale:$worst"
done
[[ -z ${soft:-} ]] || fail "soft windows (grey per 1000):$soft"
pass "windows are shown pixel for pixel at 125, 150 and 175 %"
