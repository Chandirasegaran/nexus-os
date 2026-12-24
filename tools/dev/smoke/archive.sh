# Archives: every page (Browse, Create, Tools, Queue, Help), dark and light,
# password round trip, search, partial unpack, and 640x480 layout.
# shellcheck shell=bash
. "$(dirname "${BASH_SOURCE[0]}")/lib.sh"
export NEXUS_ARCHIVE_DEBUG=$XDG_RUNTIME_DIR/archive.sock XDG_DATA_HOME=$HOME/data
mkdir -p "$XDG_CONFIG_HOME/nexus" "$XDG_DATA_HOME" "$HOME/w/pack/inner"
printf '[appearance]\ndark = true\n' >"$XDG_CONFIG_HOME/nexus/settings.toml"
python3 -I - "$HOME/w/test.zip" <<'NX_PY_END'
import sys, zipfile
with zipfile.ZipFile(sys.argv[1], "w") as z:
    z.writestr("docs/letter.txt", "dear")
    z.writestr("docs/more/notes.txt", "notes")
    z.writestr("readme.txt", "read me")
    z.writestr("தமிழ்.txt", "வணக்கம்")
    z.writestr("../evil.txt", "no")
NX_PY_END
echo secret-words >"$HOME/w/pack/inner/one.txt"

dbg() {
    python3 -c 'import socket,os,sys
s=socket.socket(socket.AF_UNIX); s.connect(os.environ["NEXUS_ARCHIVE_DEBUG"]); s.sendall((sys.argv[1]+"\n").encode())
sys.stdout.write(s.makefile().read())' "$1"
}
st() {
    dbg state | python3 -c 'import json,sys
s=json.load(sys.stdin)
w=next((x for x in s["windows"] if x["focused"]), s["windows"][-1]); a=w["app"]
v=eval(sys.argv[1])
print(str(v).lower() if isinstance(v,bool) else "" if v is None else v)' "$1"
}
is() { # name want expression: waits for it
    for _ in $(seq 80); do [[ $(st "$3" 2>/dev/null) == "$2" ]] && break; sleep 0.1; done
    expect "$1" "$2" st "$3"
}
start() {
    env WAYLAND_DISPLAY="$sock" "$bin/nexus-archive" "$@" >>"$out/archive.log" 2>&1 &
    app=$!
    for _ in $(seq 80); do dbg state >/dev/null 2>&1 && break; sleep 0.1; done
    sleep 0.6
}
quit() { key ctrl+q; wait "$app" 2>/dev/null || true; }

start_comp a
start "$HOME/w/test.zip"
is "rows" "['docs', 'readme.txt', 'தமிழ்.txt']" 'a["rows"]'
is "outside refused" 1 'a["refused"]'
echo "   first frame after $(dbg stats | python3 -c 'import json,sys;s=json.load(sys.stdin);print(s["first_draw_ms"],"ms, PSS",s["pss_kb"]//1024,"MB")')"
shot browse-dark

key Return; is "into the folder" "['more', 'letter.txt']" 'a["rows"]'
key BackSpace; is "back up" "['docs', 'readme.txt', 'தமிழ்.txt']" 'a["rows"]'
key Down space; is "chosen" 1 'a["chosen"]'
key ctrl+e; is "unpacked one" "Made readme.txt" 'a["done"]'
[[ $(cat "$HOME/w/readme.txt") == "read me" && ! -e $HOME/w/docs && ! -e $HOME/evil.txt ]] || fail "unpacking a part"

key Escape ctrl+a ctrl+e; is "unpacked all" true '(a["done"] or "").startswith("Made test")'
[[ -f $HOME/w/test/docs/more/notes.txt ]] || fail "unpacking all"
key ctrl+f; xdotool type --delay 20 notes; is "search" "['docs/more/notes.txt']" 'a["rows"]'

key ctrl+2; is "create page" Create 'a["page"]'
shot create-dark
key ctrl+3; is "tools page" Tools 'a["page"]'
shot tools-dark
key ctrl+4; is "queue page" Queue 'a["page"]'
shot queue-dark
key F1; is "help sheet" help 'a["sheet"]'
shot help-dark
key Escape; is "help closed" "" 'a["sheet"]'
quit

# Pack with password and test password sheet round-trip.
start --compress "$HOME/w/pack"
is "compress opens Create page" Create 'a["page"]'
quit

if command -v 7zz >/dev/null 2>&1; then
    7zz a -t7z -mhe=on "-ppw 1" "$HOME/w/secret.7z" "$HOME/w/pack/inner" >/dev/null 2>&1
    rm -r "$HOME/w/pack"
    start "$HOME/w/secret.7z"
    is "asks password" password 'a["sheet"]'
    shot password-dark
    xdotool type --delay 20 wrong; key Return
    is "wrong password" password 'a["sheet"]'
    xdotool type --delay 20 'pw 1'; key Return
    is "unlocked 7z" "['inner']" 'a["rows"]'
    is "locked" true 'a["locked"]'
    key ctrl+e; is "unpacked with password" "Made inner" 'a["done"]'
    [[ $(cat "$HOME/w/inner/one.txt") == secret-words ]] || fail "password round trip"
    quit
fi

# Light theme: picture of every page.
printf '[appearance]\ndark = false\n' >"$XDG_CONFIG_HOME/nexus/settings.toml"
start "$HOME/w/test.zip"
is "rows light" "['docs', 'readme.txt', 'தமிழ்.txt']" 'a["rows"]'
shot browse-light
key ctrl+2; is "create light" Create 'a["page"]'
shot create-light
key ctrl+3; is "tools light" Tools 'a["page"]'
shot tools-light
key ctrl+4; is "queue light" Queue 'a["page"]'
shot queue-light
quit

# 640x480 layout check.
mkdir -p "$XDG_DATA_HOME/nexus"
printf '{"width":640,"height":480}\n' >"$XDG_DATA_HOME/nexus/archive-window.json"
start "$HOME/w/test.zip"
is "640x480 width" 640 'int(w["width"])'
is "640x480 height" 480 'int(w["height"])'
shot small-640x480
quit
stop_comp
pass "all pages dark and light, search, unpack, and 640x480"
