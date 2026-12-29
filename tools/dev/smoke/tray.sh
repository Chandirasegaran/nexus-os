#!/usr/bin/env bash
# The app tray with pretend programs of every kind. docs/tray.md.
source "$(dirname "$0")/lib.sh"
if ! python3 -c 'import dbus, gi' 2>/dev/null; then
    echo "SKIP [$name]: no python3-dbus in this image"
    exit 0
fi
source "$(dirname "$0")/shell-status.bash"
log_of="$out/tray.log"
: >"$log_of"
declare -A app=()
app() { # KIND NAME COLOUR
    python3 -B "$root/tools/dev/smoke/tray-app.py" "$1" "$2" "$3" "$log_of" 2>>"$out/tray-app.log" &
    app[$2]=$!
}
said() { wait_for "$log_of" "^$1\$" "${2:-1}" || fail "not said: $1"; }
# find RRGGBB: the middle of that colour in the top bar.
find_colour() {
    shot find
    convert "$out/find.png" -crop 1280x40+0+0 +repage -fill black +opaque "#$1" -fill white -opaque "#$1" \
        -trim -format '%w %h %X %Y' info: | tr -d + | awk '{print int($3 + $1 / 2), int($4 + $2 / 2), $1}'
}
at() { # RRGGBB: sets x y
    local w
    for _ in $(seq 30); do
        read -r x y w < <(find_colour "$1")
        ((w > 8 && w < 60)) && return 0
        sleep 0.1
    done
    fail "no icon of colour $1 in the bar"
}

# go: onto it in one jump, as a fast flick does.
go() { move 640 400; move "$x" "$y"; }

# NEXUS_TRAY_LOOK="SCALE DARK": only pictures.
if [[ -n ${NEXUS_TRAY_LOOK:-} ]]; then
    mkdir -p "$XDG_CONFIG_HOME/nexus"
    read -r scale dark <<<"$NEXUS_TRAY_LOOK"
    printf '[appearance]\ndark = %s\n[display]\nscale = %s\n' "$dark" "$scale" >"$XDG_CONFIG_HOME/nexus/settings.toml"
fi

start_comp
"$bin/nexus-tray-watcher" >"$out/watcher.log" 2>&1 &
watcher=$!
for _ in $(seq 50); do
    gdbus introspect --session -d org.kde.StatusNotifierWatcher -o /StatusNotifierWatcher >/dev/null 2>&1 && break
    sleep 0.1
done
app pixels red E02020
said "red: tray true"
start_shell
move 640 400
sleep 2
at E02020
pass "a program from before the shell is there"
app theme green 20C040
app name fox 000000
app attention blue 2060E0
app menuonly pink E040C0
at 20C040; at E040C0
sleep 0.5
shot five
pass "pixels, a theme folder of its own, a name and an attention dot"
n=$(idle_frames 3)
((n == 0)) || fail "$n frames while nothing changed"
pass "0 frames in 3 s"

if [[ -n ${NEXUS_TRAY_LOOK:-} ]]; then
    at E02020; go; xdotool click 3; sleep 0.8; shot menu
    kill "${app[@]}"
    pass "pictures"
    exit 0
fi
at E02020
click "$x" "$y"
said "red: activate"
said "red: token"
xdotool click 2; said "red: middle"
xdotool click 4; said "red: scroll 120 vertical"
pass "click with a token, middle click and the wheel"
go
xdotool click 3
sleep 0.8
shot menu
(($(differ_in 200x100+$((x + 20))+60 five menu) > 1000)) || fail "the menu is not below its icon"
key Down; key Down; key Return
sleep 0.5
shot submenu
key Down; key Down; key Return
said "red: clicked 21"
pass "a submenu line by keyboard"
at E040C0
go
click "$x" "$y"
sleep 0.6
key Down; key Return
said "pink: clicked 1"
pass "a program with only a menu shows it on a left click"

app nomenu sand E0C040
app mute grey 707880
app huge big 30D0D0
app pixels last 9050F0
sleep 1.5
at E02020
move "$x" "$y"; sleep 0.4
shot many
app busy hot A05A5A
sleep 2
kill "${app[hot]}"
key super+b
for _ in 1 2 3 4 5; do key Right; done
sleep 0.3
shot arrow
key Return
sleep 0.8
shot more
pass "the sixth and later ones are behind the arrow"
key Escape
# Two programs swap places.
at E02020; rx=$x
at 20C040; gx=$x
drag "$rx" "$y" "$gx" "$y"
sleep 0.5
at E02020; nx=$x
# The place depends on the width of the date beside it, and may round otherwise.
((nx >= gx - 1 && nx <= gx + 1)) || fail "not moved: $rx to $nx, wanted $gx"
python3 - "$XDG_CONFIG_HOME/nexus/settings.toml" <<P || fail "the order was not kept"
import sys, tomllib
order = tomllib.load(open(sys.argv[1], "rb"))["tray"]["order"]
sys.exit(order.index("red") <= order.index("green"))
P
! grep -q "red: activate" <(tail -n +$(($(grep -n 'red: activate' "$log_of" | head -1 | cut -d: -f1) + 1)) "$log_of") || fail "a drag also clicked"
pass "dragging changes the order, and is kept"

kill -9 "${app[green]}"
sleep 1
read -r _ _ w < <(find_colour 20C040)
((w < 8 || w > 40)) || fail "the icon of a dead program stayed"
pass "a program that dies loses its icon"
kill "$shell_pid"; wait "$shell_pid" 2>/dev/null || true
start_shell
at E02020
pass "the icons are back with a new shell"
kill "$watcher"; sleep 0.3
"$bin/nexus-tray-watcher" >>"$out/watcher.log" 2>&1 &
said "red: tray true" 2
at E02020
pass "and with a new watcher"
at E02020
go; xdotool click 3; sleep 0.8
key End; key Return
said "red: clicked 6"
alive "after the tray"
kill -0 "$shell_pid" || fail "the shell died"
kill "${app[@]}" 2>/dev/null || true
pass "done"
