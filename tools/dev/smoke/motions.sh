#!/usr/bin/env bash
# Quick motions of our apps, shown with Files: a new folder's page moves in,
# then nothing is drawn; a menu opened by key appears at the chosen item; with
# "reduce motion" nothing moves.
source "$(dirname "$0")/lib.sh"
export NEXUS_FILES_DEBUG=$XDG_RUNTIME_DIR/files.sock XDG_DATA_HOME=$HOME/data XDG_CACHE_HOME=$HOME/cache
mkdir -p "$XDG_CONFIG_HOME/nexus" "$XDG_DATA_HOME" "$HOME/t/Folder"
conf=$XDG_CONFIG_HOME/nexus/settings.toml
printf '[appearance]\ndark = true\n' >"$conf"
for n in 1 2 3 4 5 6; do printf '%s\n' "$n" >"$HOME/t/Folder/note$n.txt"; done

dbg() {
    python3 -c 'import socket,os,sys
s=socket.socket(socket.AF_UNIX); s.connect(os.environ["NEXUS_FILES_DEBUG"]); s.sendall((sys.argv[1]+"\n").encode())
sys.stdout.write(s.makefile().read())' "$1"
}
# st EXPR: over w, the window, and a, its app.
st() {
    dbg state | python3 -c 'import json,sys
w=json.load(sys.stdin)["windows"][-1]; a=w["app"]
v=eval(sys.argv[1])
print(str(v).lower() if isinstance(v,bool) else "" if v is None else v)' "$1"
}
is() { expect "$1" "$2" st "$3"; }
draws() { dbg stats | python3 -c 'import json,sys; print(json.load(sys.stdin)["draws"])'; }
# At rest: two seconds without a frame come soon (what was read from the disk
# may still arrive first). Asking for the count draws one itself.
rest() {
    sleep 1.5
    local before n=1 i
    for ((i = 0; i < 4 && n > 0; i++)); do
        before=$(draws)
        sleep 2
        n=$(($(draws) - before - 1))
    done
    ((n <= 0)) || fail "$1: $n frames in 2 s while idle"
    is "$1: nothing moving" false 'w["moving"]'
}
# frames KEY: how many are drawn after it.
frames() {
    local before
    before=$(draws)
    key "$1"
    sleep 1.2
    echo $(($(draws) - before))
}

start_comp a
env WAYLAND_DISPLAY="$sock" "$bin/nexus-files" "$HOME/t" >>"$out/files.log" 2>&1 &
for _ in $(seq 100); do dbg state >/dev/null 2>&1 && break; sleep 0.05; done
is "the folder" "['Folder']" 'a["names"]'
rest "at start"

move 1200 750
key Home
rest "after a selection"
moved=$(frames Return)
is "opened" 6 'len(a["names"])'
rest "after the page"
back=$(frames alt+Left)
is "back" "['Folder']" 'a["names"]'
rest "after going back"
pass "a new folder moves in and then nothing is drawn ($moved and $back frames)"

# A menu by key lies at the item, not at the mouse.
key Home
key Menu
is "a menu" menu 'w["overlay"]'
is "at the chosen item" true '(lambda p, m: abs(m[0] - p[1]) < 120 and 0 < m[1] - p[2] < 120)(next(p for p in a["points"] if p[0] == "Folder"), w["menu_at"])'
shot menu-at-item
key Escape
rest "after a menu"
pass "a menu opened by key appears at the control"

printf '[appearance]\ndark = true\nreduce_motion = true\n' >"$conf"
sleep 1.5
key Home
rest "reduce motion"
still=$(frames Return)
is "opened" 6 'len(a["names"])'
is "nothing moves" false 'w["moving"]'
((moved >= still + 3)) || fail "the same number of frames with and without motion: $moved and $still"
rest "after the page, reduced"
pass "reduce motion: $still frames instead of $moved"
! grep -q panicked "$out/files.log" || fail "a panic was logged"
