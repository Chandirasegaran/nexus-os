# Installing and removing through the window with the real nexus-appd: the
# sheet shows how far it is, a second install waits, closing stops nothing, a
# notification says how it ended. Only in a container.
# accounts
# shellcheck shell=bash
[[ -f /.dockerenv ]] || { echo "SKIP [apps-jobs]: only in a container"; exit 0; }
. "$(dirname "${BASH_SOURCE[0]}")/lib.sh"
[[ $(id -u) == 0 ]] || { echo "SKIP [$name]: not root"; exit 0; }
if ! command -v dpkg-repack >/dev/null; then
    { apt-get update -qq && apt-get install -y -qq --no-install-recommends dpkg-repack; } >/dev/null 2>&1 ||
        { echo "SKIP [$name]: dpkg-repack is not in this image and there is no network"; exit 0; }
fi
export NEXUS_APPS_DEBUG=$XDG_RUNTIME_DIR/apps.sock XDG_DATA_HOME=$HOME/data
mkdir -p "$XDG_CONFIG_HOME/nexus" "$XDG_DATA_HOME"
printf '[appearance]\ndark = true\n' >"$XDG_CONFIG_HOME/nexus/settings.toml"
work=$(mktemp -d)
chmod 755 "$work"
gate=$work/gate
trap 'touch "$gate"; kill $(jobs -p) 2>/dev/null || true; pkill -f "$bin/nexus-app" 2>/dev/null || true; dpkg --purge --force-all nx-slow nx-quick nx-fail >/dev/null 2>&1 || true' EXIT

deb() { # name postinst [with a menu entry]
    local d="$work/build/$1"
    mkdir -p "$d/DEBIAN" "$d/usr/share/$1"
    echo 1 >"$d/usr/share/$1/version"
    printf 'Package: %s\nVersion: 1.0\nArchitecture: all\nMaintainer: Test <test@invalid>\nDescription: a test package\n' "$1" >"$d/DEBIAN/control"
    printf '#!/bin/sh\n%s\n' "$2" >"$d/DEBIAN/postinst"
    chmod 755 "$d/DEBIAN/postinst"
    if [[ -n ${3:-} ]]; then
        mkdir -p "$d/usr/share/applications"
        printf '[Desktop Entry]\nType=Application\nName=%s\nExec=true\n' "$3" >"$d/usr/share/applications/$1.desktop"
    fi
    dpkg-deb --root-owner-group -b "$d" "$HOME/$1.deb" >/dev/null
}
# The slow one waits in its script until the gate is there.
deb nx-slow "for i in \$(seq 600); do [ -e $gate ] && exit 0; sleep 0.2; done; exit 1" "Slow Paint"
deb nx-quick "exit 0"
deb nx-fail "echo no >&2; exit 1"

cat >"$work/bus.conf" <<XML
<busconfig><type>system</type><listen>unix:path=$work/system.sock</listen>
<policy context="default"><allow own="*"/><allow send_destination="*"/><allow receive_sender="*"/><allow user="*"/></policy>
</busconfig>
XML
dbus-daemon --config-file="$work/bus.conf" --nofork >"$out/system-bus.log" 2>&1 &
for _ in $(seq 50); do [[ -S $work/system.sock ]] && break; sleep 0.1; done
export DBUS_SYSTEM_BUS_ADDRESS=unix:path=$work/system.sock
mock="$root/tools/dev/smoke/jobs_mock.py"
python3 -B "$mock" polkit >"$out/polkit.log" 2>&1 &
python3 -B "$mock" notes "$out/notes.txt" >"$out/notes.log" 2>&1 &
wait_for "$out/polkit.log" ready
wait_for "$out/notes.log" ready
touch "$out/notes.txt"
(while true; do "$bin/nexus-appd" >>"$out/appd.log" 2>&1; sleep 0.3; done) &

dbg() {
    python3 -c 'import socket,os,sys
s=socket.socket(socket.AF_UNIX); s.connect(os.environ["NEXUS_APPS_DEBUG"]); s.sendall((sys.argv[1]+"\n").encode())
sys.stdout.write(s.makefile().read())' "$1"
}
st() {
    dbg state | python3 -c 'import json,sys
s=json.load(sys.stdin); a=s["windows"][-1]["app"]
v=eval(sys.argv[1])
print(str(v).lower() if isinstance(v,bool) else "" if v is None else v)' "$1"
}
is() { expect "$1" "$2" st "$3"; }
# until_is EXPR WANT: up to 60 s, for what takes dpkg a while.
until_is() {
    for _ in $(seq 600); do [[ $(st "$1" 2>/dev/null) == "$2" ]] && return 0; sleep 0.1; done
    fail "waited for $1 to be '$2', got '$(st "$1")': $(st 'a["sheet"]')"
}
shot() { sleep 0.8; import -window root "$out/$1.png"; }
open() { env WAYLAND_DISPLAY="$sock" "$bin/nexus-apps" "$@" >>"$out/apps.log" 2>&1 & }
status() { dpkg-query -W -f='${db:Status-Status}' "$1" 2>/dev/null || echo none; }
theme() {
    printf '[appearance]\ndark = %s\n' "$1" >"$XDG_CONFIG_HOME/nexus/settings.toml"
    sleep 1.5
}

start_comp a
open "$HOME/nx-slow.deb"
app=$!
for _ in $(seq 100); do [[ $(st 'a["sheet"]["deb"]' 2>/dev/null) == nx-slow ]] && break; sleep 0.1; done
is "the package is shown" nx-slow 'a["sheet"]["deb"]'
xdotool key Return
is "the sheet is the job's at once" nx-slow 'a["sheet"]["job"]'
until_is 'a["sheet"]["line"].startswith("Installing")' true
# Again: nothing, and above all no second job.
xdotool key Return Return
is "one job" 1 'len(a["jobs"])'
shot installing-dark
theme false
shot installing-light
theme true
pass "the sheet turns into the progress and cannot be pressed twice"

open "$HOME/nx-quick.deb"
until_is 'a["sheet"].get("deb")' nx-quick
xdotool key Return
is "the second waits" "Waiting for nx-slow" 'a["sheet"]["line"]'
shot waiting-dark
xdotool key Escape
is "the sheet closes" "" 'a["sheet"]'
is "and both go on" 2 'len(a["jobs"])'
shot list-dark
theme false
shot list-light
theme true
pass "a second install waits in line"

xdotool key ctrl+w
sleep 1.5
kill -0 "$app" 2>/dev/null || fail "closing the window ended the program and its work"
[[ $(status nx-slow) != installed ]] || fail "finished too early"
open
until_is 'len(a["jobs"])' 2
pass "closing and opening keeps the state"
xdotool key ctrl+w
sleep 1
touch "$gate"
wait_for "$out/notes.txt" '^nx-slow is installed'
wait_for "$out/notes.txt" '^nx-quick is installed'
[[ $(status nx-slow) == installed && $(status nx-quick) == installed ]] || fail "not installed: $(status nx-slow) $(status nx-quick)"
for _ in $(seq 100); do kill -0 "$app" 2>/dev/null || break; sleep 0.1; done
! kill -0 "$app" 2>/dev/null || fail "the program stayed after its last job"
pass "without a window it finishes, says so and leaves"

open --uninstall nx-slow
app=$!
sleep 3
xdotool key Return
until_is 'a["sheet"].get("line")' "Slow Paint is removed"
[[ $(status nx-slow) != installed ]] || fail "still installed"
shot removed-dark
xdotool key Escape
pass "a removal shows its progress and its end"

rm -f "$gate"
open "$HOME/nx-slow.deb"
until_is 'a["sheet"].get("deb")' nx-slow
xdotool key Return
until_is 'a["sheet"]["line"].startswith("Installing")' true
touch "$gate"
until_is 'a["sheet"]["line"]' "nx-slow is installed"
is "with Open" true 'a["sheet"]["open"]'
shot installed-dark
theme false
shot installed-light
theme true
xdotool key Escape
pass "installed, with Open"

open "$HOME/nx-fail.deb"
until_is 'a["sheet"].get("deb")' nx-fail
xdotool key Return
until_is 'a["sheet"]["line"]' "nx-fail was not installed"
shot failed-dark
# Close, then Details.
xdotool key Tab Tab Return
shot failed-details-dark
theme false
shot failed-details-light
xdotool key Escape
pass "a failure is said plainly, with details"
