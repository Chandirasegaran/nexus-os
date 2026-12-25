# Disks in the side bar: mount, eject, unlock, against a fake UDisks2 on a bus
# of the scenario's own. Needs python3-dbusmock.
# shellcheck shell=bash
. "$(dirname "${BASH_SOURCE[0]}")/lib.sh"
if ! python3 -c 'import dbusmock' 2>/dev/null; then
    echo "SKIP [$name]: no python3-dbusmock in this image"
    exit 0
fi
export NEXUS_FILES_DEBUG=$XDG_RUNTIME_DIR/files.sock XDG_DATA_HOME=$HOME/data XDG_CACHE_HOME=$HOME/cache
mkdir -p "$XDG_CONFIG_HOME/nexus" "$XDG_DATA_HOME"
printf '[appearance]\ndark = true\n' >"$XDG_CONFIG_HOME/nexus/settings.toml"
files=$bin/nexus-files
t=$HOME/t
mkdir -p "$t"

dbg() {
    python3 -c 'import socket,os,sys
s=socket.socket(socket.AF_UNIX); s.connect(os.environ["NEXUS_FILES_DEBUG"]); s.sendall((sys.argv[1]+"\n").encode())
sys.stdout.write(s.makefile().read())' "$1"
}
st() {
    dbg state | python3 -c 'import json,sys
s=json.load(sys.stdin)
w=next((x for x in s["windows"] if x["focused"]), s["windows"][-1]); a=w["app"]
v=eval(sys.argv[1])
print(str(v).lower() if isinstance(v,bool) else "" if v is None else v)' "$1"
}
winrect() {
    msg windows | python3 -c 'import json,sys
ws=json.load(sys.stdin)["windows"]; w=next((w for w in ws if w["focused"]), ws[-1]); r=w["rect"]; print(r["x"],r["y"],r["w"],r["h"])'
}
nwin() { msg windows | python3 -c 'import json,sys; print(len(json.load(sys.stdin)["windows"]))'; }
at() { local x y _w _h; read -r x y _w _h < <(winrect); move $((x + $1)) $((y + $2)); xdotool click "${3:-1}"; sleep 0.3; }
run() { xdotool type --delay 15 -- "$1"; sleep 0.3; }
is() { expect "$1" "$2" st "$3"; }
there() { for _ in $(seq 50); do [[ -e $1 ]] && return 0; sleep 0.1; done; fail "$2: $1 is not there"; }
away() { for _ in $(seq 50); do [[ ! -e $1 ]] && return 0; sleep 0.1; done; fail "$2: $1 is still there"; }
# spot NAME [list]: window coordinates of a thing in the view or the side bar.
spot() {
    st "next(f'{int(p[1])} {int(p[2])}' for p in a['${2:-points}'] if p[0]=='$1')"
}
on() { local x y; read -r x y < <(spot "$1" "${3:-points}"); at "$x" "$y" "${2:-1}"; }
twice() { local x y wx wy _w _h; read -r x y < <(spot "$1"); read -r wx wy _w _h < <(winrect); move $((wx + x)) $((wy + y)); xdotool click --repeat 2 --delay 80 1; sleep 0.5; }
# pull FROM TO [list]: drag a thing onto another.
pull() {
    local x y u v wx wy _w _h
    read -r x y < <(spot "$1")
    read -r u v < <(spot "$2" "${3:-points}")
    read -r wx wy _w _h < <(winrect)
    drag $((wx + x)) $((wy + y)) $((wx + u)) $((wy + v)) "${4:-}"
}

cat >"$XDG_RUNTIME_DIR/system.conf" <<CONF
<busconfig><type>session</type><listen>unix:path=$XDG_RUNTIME_DIR/system.bus</listen>
<policy context="default"><allow send_destination="*" eavesdrop="true"/><allow eavesdrop="true"/><allow own="*"/></policy></busconfig>
CONF
dbus-daemon --config-file "$XDG_RUNTIME_DIR/system.conf" --nofork >"$out/dbus.log" 2>&1 &
export DBUS_SYSTEM_BUS_ADDRESS="unix:path=$XDG_RUNTIME_DIR/system.bus"
for _ in $(seq 100); do [[ -S "$XDG_RUNTIME_DIR/system.bus" ]] && break; sleep 0.05; done
python3 -m dbusmock --system -m org.freedesktop.UDisks2 /org/freedesktop/UDisks2 org.freedesktop.DBus.ObjectManager >"$out/mock.log" 2>&1 &
mock() { python3 -B "$root/tools/dev/smoke/files-mocks.py" "$@"; }
stick=$XDG_RUNTIME_DIR/media/STICK
secret=$XDG_RUNTIME_DIR/media/SECRET
mkdir -p "$stick" "$secret"
echo from-stick >"$stick/on-stick.txt"
echo from-secret >"$secret/on-secret.txt"
mock setup "$stick" "$secret"

start_comp a
env WAYLAND_DISPLAY="$sock" "$files" "$t" >>"$out/files.log" 2>&1 &
app=$!
for _ in $(seq 100); do dbg state >/dev/null 2>&1 && [[ $(nwin) -ge 1 ]] && break; sleep 0.05; done
sleep 1
is "the stick is offered" true 'any(p[0]=="STICK" for p in a["side"])'
# The Disks page: a card for each, and a click on one opens it.
on Disks 1 side; is "the Disks page" disks 'a["place"]'
sleep 0.5; shot disks-page
on STICK 1 side; is "mounted and shown" "$stick" 'a["place"]'
is "its files" "['on-stick.txt']" 'a["names"]'
shot stick
# The eject mark sits at the right of the row.
read -r x y < <(spot STICK side)
at $((x + 111)) "$y"
expect "unmounted" 1 mock calls stick Unmount
expect "ejected" 1 mock calls drive Eject
expect "powered off" 1 mock calls drive PowerOff
is "left the stick" "$HOME" 'a["place"]'

locked=$(st 'next(p[0] for p in a["side"] if p[0].startswith("Locked"))')
on "$locked" 1 side; is "asks the passphrase" input 'a["sheet"]["kind"]'
shot unlock
run 'open sesame'; key Return
is "unlocked, mounted, shown" "$secret" 'a["place"]'
is "its files" "['on-secret.txt']" 'a["names"]'
kill $app
! grep -q panicked "$out/files.log" || fail "a panic was logged"
stop_comp
pass "files-disks"
