# What the Settings scenarios share: starting it, asking its debug socket,
# going to a row and pressing keys there. Sourced after lib.sh.
# shellcheck shell=bash
export NEXUS_SETTINGS_DEBUG=$XDG_RUNTIME_DIR/settings.sock XDG_DATA_HOME=$HOME/data XDG_STATE_HOME=$HOME/.local/state
export GSETTINGS_BACKEND=memory
mkdir -p "$XDG_CONFIG_HOME/nexus" "$XDG_DATA_HOME/nexus"
conf=$XDG_CONFIG_HOME/nexus/settings.toml
settings=$bin/nexus-settings

dbg() {
    python3 -c 'import socket,os,sys
s=socket.socket(socket.AF_UNIX); s.connect(os.environ["NEXUS_SETTINGS_DEBUG"]); s.sendall((sys.argv[1]+"\n").encode())
sys.stdout.write(s.makefile().read())' "$1"
}
# st EXPRESSION: over `a`, the window's state, and `r`, its rows by id.
st() {
    dbg state | python3 -c 'import json,sys
a=json.load(sys.stdin)["windows"][-1]["app"]
r={x["id"]:x for x in a["rows"]}
v=eval(sys.argv[1])
print(str(v).lower() if isinstance(v,bool) else "" if v is None else v)' "$1"
}
is() { expect "$1" "$2" st "$3"; }
value() { is "$1" "$2" "r['$3']['value']"; }
# saved SECTION KEY: what the settings file holds.
saved() {
    python3 -c 'import sys,tomllib
v=tomllib.load(open(sys.argv[1],"rb"))
for k in sys.argv[2:]: v=v[k]
print(str(v).lower() if isinstance(v,bool) else v)' "$conf" "$@"
}
kept() { local what=$1 want=$2; shift 2; expect "$what" "$want" saved "$@"; }
nwin() { msg windows | python3 -c 'import json,sys; print(len(json.load(sys.stdin)["windows"]))'; }

app=""
start() {
    env WAYLAND_DISPLAY="$sock" "$settings" "$@" >>"$out/settings.log" 2>&1 &
    app=$!
    for _ in $(seq 100); do dbg state >/dev/null 2>&1 && [[ $(nwin) -ge 1 ]] && break; sleep 0.05; done
    sleep 0.8
}
quit() { kill "$app" 2>/dev/null || true; wait "$app" 2>/dev/null || true; rm -f "$NEXUS_SETTINGS_DEBUG"; sleep 0.5; }
# go PAGE ROW: a second start takes the one window there is to that row.
go() {
    env WAYLAND_DISPLAY="$sock" "$settings" --page "$1" --row "$2" >>"$out/settings.log" 2>&1 ||
        fail "the second start failed"
    is "--page $1" "$1" 'a["page"]'
    is "--row $2" "$2" 'a["focus"]'
    sleep 0.2
}
# Where the window is now, and a click at a place inside it.
origin() {
    msg windows | python3 -c 'import json,sys
r=json.load(sys.stdin)["windows"][-1]["rect"]; print(r["x"], r["y"])'
}
click_in() { local wx wy; read -r wx wy < <(origin); click $((wx + $1)) $((wy + $2)); }
# at ROW: click it.
at() {
    local x y
    read -r x y < <(st "'%d %d' % (r['$1']['x'], r['$1']['y'])")
    click_in "$x" "$y"
}
