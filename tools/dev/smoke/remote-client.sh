# The Remote desktop app against xrdp: sign in, certificate, picture, keys,
# a changed certificate. Needs the test image with xrdp.
# accounts
# shellcheck shell=bash
command -v xrdp >/dev/null || { echo "SKIP [remote-client]: no xrdp in this image"; exit 0; }
. "$(dirname "${BASH_SOURCE[0]}")/lib.sh"
. "$root/tools/dev/rdp-xrdp.sh"
export NEXUS_REMOTE_DEBUG=$XDG_RUNTIME_DIR/remote.sock XDG_CACHE_HOME=$HOME/cache
mkdir -p "$XDG_CONFIG_HOME/nexus"
printf '[appearance]\ndark = true\n' >"$XDG_CONFIG_HOME/nexus/settings.toml"

dbg() {
    python3 -c 'import socket,os,sys
s=socket.socket(socket.AF_UNIX); s.connect(os.environ["NEXUS_REMOTE_DEBUG"]); s.sendall((sys.argv[1]+"\n").encode())
sys.stdout.write(s.makefile().read())' "$1"
}
st() {
    dbg state | python3 -c 'import json,sys
w=json.load(sys.stdin)["windows"][-1]; a=w["app"]
v=eval(sys.argv[1])
print(str(v).lower() if isinstance(v,bool) else "" if v is None else v)' "$1"
}
stats() { dbg stats | python3 -c 'import json,sys;print(json.load(sys.stdin)[sys.argv[1]])' "$1"; }
is() { expect "$1" "$2" st "$3"; }
launch() {
    env WAYLAND_DISPLAY="$sock" "$bin/nexus-remote" "$@" >>"$out/remote.log" 2>&1 &
    app=$!
    for _ in $(seq 60); do dbg state >/dev/null 2>&1 && break; sleep 0.1; done
}
quit() { kill "$app" 2>/dev/null || true; wait "$app" 2>/dev/null || true; rm -f "$NEXUS_REMOTE_DEBUG"; }

trap 'kill $(jobs -p) "${rdp_pids[@]}" 2>/dev/null || true' EXIT
start_xrdp || fail "no server"
printf 'full address:s:127.0.0.1\nusername:s:%s\n' "$rdp_user" >"$HOME/Test box.rdp"

start_comp a
launch
is "empty list" 0 'len(a["computers"])'
sleep 0.5; shot empty
quit

launch "$HOME/Test box.rdp"
is "the file asks to sign in" sign-in 'a["sheet"]'
sleep 0.8; shot sign-in
text_in "$rdp_password"; key Return
is "first sight asks" certificate 'a["sheet"]'
sleep 0.8; shot certificate
key Return
is "Enter alone does not trust" certificate 'a["sheet"]'
# Cancel, then the trusting button.
key Tab Tab; key Return
is "connected" true 'a["connected"]'
for _ in $(seq 100); do [[ -s $rdp_typed ]] && break; sleep 0.2; done
sleep 1.5; shot session
text_in "nexus"; key Return
for _ in $(seq 50); do grep -q nexus "$rdp_typed" && break; sleep 0.1; done
grep -q nexus "$rdp_typed" || fail "the keys did not arrive: $(head -3 "$rdp_typed")"
pass "keys arrive"
# Ctrl+W belongs to the other side.
key ctrl+w
for _ in $(seq 50); do grep -q '\^W' "$rdp_typed" && break; sleep 0.1; done
grep -q '\^W' "$rdp_typed" || fail "Ctrl+W did not go across"
is "still connected" true 'a["connected"]'
n=$(stats draws); sleep 2; m=$(stats draws)
echo "frames in 2 s while nothing moves: $((m - n)), $(stats pss_kb) kB" | tee "$out/numbers.out"
key ctrl+alt+Return; sleep 1.5; shot full
key ctrl+alt+Return; sleep 1
grep -q "$rdp_password" "$XDG_CONFIG_HOME/nexus/remote.json" && fail "the password was saved"
pass "no password on disk"
[[ $(stat -c %a "$XDG_CONFIG_HOME/nexus/remote.json") == 600 ]] || fail "the list is readable by others"
quit

new_xrdp_certificate || fail "no server again"
launch
is "saved" 1 'len(a["computers"])'
sleep 0.8; shot list
text_in "test"; key Return
is "sign in again" sign-in 'a["sheet"]'
text_in "$rdp_password"; key Return
is "a changed certificate warns" certificate-changed 'a["sheet"]'
sleep 0.8; shot changed
key Return
is "and Enter does not accept it" certificate-changed 'a["sheet"]'
key Escape
is "cancelled" "" 'a["sheet"]'
is "not connected" false 'a["connected"]'
quit
stop_comp
pass "done"
