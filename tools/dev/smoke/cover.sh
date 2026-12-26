#!/usr/bin/env bash
# The lock screen's cover and corner: a typed first letter, the music card with
# a stand-in player, the menus by keyboard, less motion, the on-screen
# keyboard, and no frames while nothing happens.
# accounts
source "$(dirname "$0")/lib.sh"
[[ -f /.dockerenv && $(id -u) == 0 ]] || { echo "SKIP [$name]: needs root in a container"; exit 0; }

# A test value for this container's own root account.
pw=nx-lock-test
echo "root:$pw" | chpasswd
install -m 644 "$root/distro/overlay/etc/pam.d/nexus-lock" /etc/pam.d/nexus-lock
export USER=root

# A system bus of our own with a stand-in logind.
export DBUS_SYSTEM_BUS_ADDRESS="unix:path=$XDG_RUNTIME_DIR/system-bus"
printf '<busconfig><type>system</type><listen>%s</listen><auth>EXTERNAL</auth><policy context="default"><allow user="*"/><allow own="*"/><allow send_destination="*"/><allow receive_sender="*"/></policy></busconfig>\n' \
    "$DBUS_SYSTEM_BUS_ADDRESS" >"$out/bus.conf"
dbus-daemon --config-file="$out/bus.conf" --nofork >"$out/bus.log" 2>&1 &
sleep 0.5
convert -size 300x300 gradient:'#E8A13A-#7A2E8E' "$out/art.png"
: >"$out/calls"
python3 -I "$root/tools/dev/smoke/cover-mocks.py" logind "$out/calls" >"$out/logind.log" 2>&1 &
python3 -I "$root/tools/dev/smoke/cover-mocks.py" player "$out/calls" "file://$out/art.png" >"$out/player.log" 2>&1 &
wait_for "$out/player.log" ready

mkdir -p "$XDG_CONFIG_HOME/nexus" "$HOME/.cache/nexus"
export XDG_CACHE_HOME="$HOME/.cache"
printf '[weather.city]\nname = "Testville"\nlatitude = 13.0\nlongitude = 80.2\n%s' "$late_repeat" >"$XDG_CONFIG_HOME/nexus/settings.toml"
printf '{"places":[{"city":"Testville","latitude":13.0,"longitude":80.2,"at":%s,"temperature":28.2,"feels":30,"code":3,"day":true,"humidity":60,"wind":8,"from":90,"rain":0,"cloud":90,"offset":0,"hours":[],"days":[]}]}' "$(date +%s)" >"$XDG_CACHE_HOME/nexus/weather.json"

lock() { msg action lock >/dev/null; expect "lock" true stat_of locked; sleep "${1:-2.5}"; }
unlock() { xdotool type --delay 30 "$1"; key Return; expect "unlock" false stat_of locked; }
calls() { tr '\n' ' ' <"$out/calls"; }
frames_over() { # seconds
    local before
    before=$(stat_of frames)
    sleep "$1"
    echo $(($(stat_of frames) - before))
}

start_comp "" NEXUS_LOCKER="$bin/nexus-lock" NEXUS_XWAYLAND=0
start_shell
move 640 400
for _ in $(seq 50); do [[ -e $XDG_RUNTIME_DIR/nexus-cover ]] && break; sleep 0.1; done
expect "the shell leaves the picture as plain pixels" "262152 600" stat -c '%s %a' "$XDG_RUNTIME_DIR/nexus-cover"
shot desktop
lock
move 1279 0
sleep 1
shot cover
(($(differ desktop cover) > 100000)) || fail "no cover"
pass "the cover appears, over a shell that left the music's picture"

# Nothing moves: at most the minute.
sleep 2
idle=$(frames_over 10)
echo "   frames over 10 s on an idle cover: $idle"
((idle <= 1)) || fail "the idle cover draws"
pid=$(pgrep -n -x nexus-lock)
echo "   PSS nexus-lock: $(pss "$pid") MB"
pass "an idle cover draws no frame but the clock's"

# The music's buttons, by keyboard. Tab does not leave the cover.
key Tab; key Return
key Tab; key Return
key Tab; key Return
expect "the three buttons" "Previous PlayPause Next " calls
sleep 1
shot paused
key shift+Tab; key Return
expect "play again" "Previous PlayPause Next PlayPause " calls
pass "the music card: previous, play or pause, next, and nothing else"

# The menus by keyboard alone. Escape clears the focus, Shift+Tab is then power.
: >"$out/calls"
key Escape; key shift+Tab; key Return
sleep 0.5
shot power-menu
# The line that asks for a key, not the clock: its minute may turn.
(($(differ_in 300x40+490+745 cover power-menu) < 50)) || fail "Shift+Tab left the cover"
key Return
expect "sleep" "Suspend 0 " calls
: >"$out/calls"
key Return; key Down; key Return
sleep 0.5
shot confirm
key Return
sleep 0.5
[[ -z $(calls) ]] || fail "Enter on the confirmation did not cancel: $(calls)"
key Return; key Down; key Down; key Return; key Tab; key Return
expect "shut down, confirmed" "PowerOff 0 " calls
expect "still locked" true stat_of locked
pass "power menu by keyboard: sleep at once, restart and shut down ask first"

# A letter typed on the cover is the first of the password.
key Escape
unlock "$pw"
pass "the first typed letter arrives: the password typed on the cover unlocks"

# Without a key the password step goes back to the cover.
kill "$shell_pid"
stop_comp
start_comp idle NEXUS_LOCKER="$bin/nexus-lock" NEXUS_XWAYLAND=0 NEXUS_LOCK_IDLE_S=3
lock
move 1279 0
sleep 0.5
shot c1
xdotool type abc
sleep 1
shot typed
(($(differ_in 340x60+470+300 c1 typed) > 500)) || fail "no password step"
sleep 4
shot back
(($(differ c1 back) < 3000)) || fail "the cover did not return: $(differ c1 back)"
unlock "$pw"
stop_comp
pass "after the idle time the cover returns and what was typed is gone"

# Less motion, chosen in the accessibility menu and kept for the desktop.
start_comp motion NEXUS_LOCKER="$bin/nexus-lock" NEXUS_XWAYLAND=0
lock
move 1279 0
key shift+Tab; key shift+Tab; key Return
sleep 0.3
shot access-menu
before=$(stat_of frames)
xdotool key Escape Escape
sleep 0.5
key space
sleep 1
moving=$(($(stat_of frames) - before))
key Escape
sleep 1
key shift+Tab; key shift+Tab; key Return; key Down; key Down; key Return; key Escape; key Escape
expect "kept in the settings" "reduce_motion = true" grep -o 'reduce_motion = true' "$XDG_CONFIG_HOME/nexus/settings.toml"
sleep 1
before=$(stat_of frames)
xdotool key space
sleep 1
still=$(($(stat_of frames) - before))
echo "   frames from cover to password: $moving moving, $still with less motion"
# A slow renderer draws only a few pictures in the 220 ms of the movement.
((still <= 3 && moving > still + 2)) || fail "less motion does not stop the movement"
unlock "$pw"
stop_comp
pass "less motion: the password step is there at once"

# The on-screen keyboard: a password with a capital and a sign, by mouse only.
osk_pw='Nx-lock!7'
echo "root:$osk_pw" | chpasswd
printf '[lock]\nkeyboard = true\n%s' "$late_repeat" >"$XDG_CONFIG_HOME/nexus/settings.toml"
start_comp osk NEXUS_LOCKER="$bin/nexus-lock" NEXUS_XWAYLAND=0
lock
tap() { move "$1" "$2"; xdotool click 1; sleep 0.25; }
move 640 200; xdotool click 1
sleep 1
shot osk
# Where the keys are on a 1280x800 screen.
ch() { # row, place
    local x y=$((544 + $1 * 52))
    case $1 in
        3) x=$((364 + $2 * 55)) ;;
        *) x=$((288 + $2 * 64)) ;;
    esac
    tap "$x" "$y"
}
shift_() { tap 296 700; }
enter_() { tap 952 752; }
shift_; ch 3 6          # N
ch 3 2                  # x
ch 0 10                 # -
ch 2 8; ch 1 8; ch 3 3; ch 2 7  # lock
shift_; ch 0 0          # !
ch 0 6                  # 7
shot osk-typed
enter_
expect "the on-screen keyboard unlocks" false stat_of locked
stop_comp
! grep -qF "$osk_pw" "$out"/comp*.log || fail "the password is in a log"
echo "root:$pw" | chpasswd
pass "the on-screen keyboard types a password that unlocks, and it is in no log"
