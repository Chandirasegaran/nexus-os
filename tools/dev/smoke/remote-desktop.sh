# Remote desktop: a session with our client and one with FreeRDP. See, type,
# copy, lock during a session, one at a time, Disconnect, kill, switch off,
# sign out.
# accounts
# shellcheck shell=bash
. "$(dirname "${BASH_SOURCE[0]}")/lib.sh"
. "$root/tools/dev/rdp-remoted.sh"

start_remote_comp
start_shell
open_foot 1 -o colors.background=ff00ff --maximized -e sh -c \
    "stty -icanon min 1; cat -v >>$typed"
sleep 1

listening && fail "the port is open before anything was switched on"
: >"$deny"
helper RemoteSet "string:$rdp_user" "string:$(hash_of "$rdp_password")" >/dev/null 2>&1 && fail "polkit said no"
mv "$deny" "$deny.was"
[[ ! -e /var/lib/nexus/remote/0.on ]] || fail "switched on although polkit said no"
pass "off: nothing listens, and no is no"

switch_on
[[ $(stat -c '%a %U' /var/lib/nexus/remote/0) == "600 root" ]] || fail "the account can be read"
grep -qF "$rdp_password" /var/lib/nexus/remote/0 && fail "the password itself is kept"
[[ $(stat -c %a "$XDG_CONFIG_HOME/nexusos/remote/key.pem") == 600 ]] || fail "the key can be read"
# The helper opens it once the program listens.
for _ in $(seq 50); do [[ $(rule) -ge 1 ]] && break; sleep 0.1; done
[[ $(rule) -ge 1 ]] || fail "no firewall rule: $(cat /tmp/remote-nft)"
pass "on: port open, rule for the private network, key and account protected"

magenta() { # file: pixels of the window
    convert "$1" -fill black +opaque '#FF00FF' -fill white -opaque '#FF00FF' \
        -format '%[fx:int(mean*w*h)]' info:
}
seen() { # new name: what our client shows now
    drive a shot "$out/$1.ppm"
    for _ in $(seq 50); do [[ -s $out/$1.ppm ]] && break; sleep 0.1; done
    sleep 0.2
    convert "$out/$1.ppm" "$out/$1.png"
    magenta "$out/$1.png"
}

drive_start a "$rdp_password" "$(fingerprint)"
wait_for "$out/a.log" '^connected'
sleep 2
[[ $(seen ours) -gt 100000 ]] || fail "our client does not see the window (ours.png)"
drive a type remote-says-hello
drive a enter
wait_for "$typed" 'remote-says-hello'
pass "our client sees the screen and types"

drive a paste from-over-there
for _ in $(seq 50); do
    [[ $(WAYLAND_DISPLAY=$sock timeout 2 wl-paste -n 2>/dev/null) == from-over-there ]] && break
    sleep 0.1
done
[[ $(WAYLAND_DISPLAY=$sock timeout 2 wl-paste -n) == from-over-there ]] || fail "the clipboard did not arrive"
env WAYLAND_DISPLAY="$sock" wl-copy from-this-side
wait_for "$out/a.log" '^clipboard from-this-side'
pass "text is copied both ways"

[[ $(ipc '{"cmd":"remote"}') == *127.0.0.1* ]] || fail "nobody is said to be connected"
sleep 0.5
shot mark
click 1040 20
sleep 0.5
shot mark-open
key Escape
free_display
freerdp second /p:"$rdp_password" +auth-only && fail "a second connection got in"
pass "one connection at a time"

msg action lock >/dev/null
expect "lock" true stat_of locked
sleep 2
[[ $(seen locked) == 0 ]] || fail "the desktop shows while locked (locked.png)"
drive a type intruder
drive a enter
sleep 3
expect "a wrong password at the lock" true stat_of locked
[[ $(seen locked2) == 0 ]] || fail "the desktop shows (locked2.png)"
grep -q intruder "$typed" && fail "typing went past the lock"
drive a type "$pw"
drive a enter
expect "unlocked from the other side" false stat_of locked
sleep 1.5
[[ $(seen unlocked) -gt 100000 ]] || fail "the window is not back"
pass "while locked only the lock screen is seen and typed into"

click 1040 20
sleep 0.5
click 1210 166
wait_for "$out/a.log" '^ended'
expect "nobody connected" '{"reply":"remote","from":null}' ipc '{"cmd":"remote"}'
pass "Disconnect in the top bar ends it: $(grep '^ended' "$out/a.log")"

freerdp free /p:"$rdp_password" /size:1280x800 +clipboard &
free=$!
sleep 5
kill -0 "$free" || fail "FreeRDP did not stay: $(tail -n 5 "$out/free.log")"
DISPLAY=$viewer import -window root "$out/freerdp.png"
[[ $(magenta "$out/freerdp.png") -gt 100000 ]] || fail "FreeRDP does not see the window (freerdp.png)"
DISPLAY=$viewer xdotool mousemove 640 400 click 1
DISPLAY=$viewer xdotool type --delay 60 freerdp-types-too
DISPLAY=$viewer xdotool key Return
wait_for "$typed" 'freerdp-types-too'
pass "FreeRDP sees the screen and types"

remoted=$(pgrep -P "$comp_pid" -f '^/usr/libexec/nexus-remoted')
[[ -n $remoted ]] || fail "no nexus-remoted"
(for _ in $(seq 200); do rule >>"$XDG_RUNTIME_DIR/rules"; sleep 0.02; done) &
watch=$!
sleep 0.2
kill -KILL "$remoted"
wait "$watch"
grep -qx 0 "$XDG_RUNTIME_DIR/rules" || fail "the rule stayed when nexus-remoted died"
wait "$free" || true
alive "after nexus-remoted was killed"
wait_port open
expect "nobody connected" '{"reply":"remote","from":null}' ipc '{"cmd":"remote"}'
pass "killed during a session: rule gone, session over, started again"

helper RemoteOff >/dev/null
wait_port closed
[[ $(rule) == 0 ]] || fail "the rule stayed after switching off"
sleep 3
listening && fail "it came back"
pass "switched off: the port is closed"

helper RemoteOn >/dev/null
ipc '{"cmd":"remote-start"}' >/dev/null
wait_port open
stop_comp
wait_port closed
for _ in $(seq 50); do [[ $(rule) == 0 ]] && break; sleep 0.1; done
[[ $(rule) == 0 ]] || fail "the rule stayed after signing out"
grep -qF "$rdp_password" "$out"/comp*.log "$out/helper.log" && fail "the password is in a log"
pass "signed out: the port is closed"
