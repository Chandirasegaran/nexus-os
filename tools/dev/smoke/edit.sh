# The text editor, by keyboard, on real files: typing, undo, search, save,
# encodings, a change from outside, and text that survives a crash.
# shellcheck shell=bash
. "$(dirname "${BASH_SOURCE[0]}")/lib.sh"
export NEXUS_EDITOR_DEBUG=$XDG_RUNTIME_DIR/editor.sock XDG_DATA_HOME=$HOME/data XDG_STATE_HOME=$HOME/state
mkdir -p "$XDG_CONFIG_HOME/nexus" "$XDG_DATA_HOME"
printf '[appearance]\ndark = true\n' >"$XDG_CONFIG_HOME/nexus/settings.toml"
editor=$bin/nexus-edit
# The test image has no Tamil font (the system has fonts-noto-core): borrow one
# if it was put here, for the pictures.
[[ -d $root/.scratch/fonts ]] && mkdir -p "$XDG_DATA_HOME/fonts" && cp "$root"/.scratch/fonts/*.ttf "$XDG_DATA_HOME/fonts/"
t=$HOME/t
mkdir -p "$t"
printf 'fn main() {\n    // greet\n    println!("hello {}", 42);\n}\n\n// தமிழ் 👨‍👩‍👧 مرحبا\n' >"$t/main.rs"
printf 'one\r\ntwo\r\n' >"$t/dos.txt"

dbg() {
    python3 -c 'import socket,os,sys
s=socket.socket(socket.AF_UNIX); s.settimeout(5); s.connect(os.environ["NEXUS_EDITOR_DEBUG"]); s.sendall((sys.argv[1]+"\n").encode())
sys.stdout.write(s.makefile().read())' "$1"
}
st() {
    dbg state | python3 -c 'import json,sys
s=json.load(sys.stdin)
w=next((x for x in s["windows"] if x["focused"]), s["windows"][-1]); a=w["app"]
v=eval(sys.argv[1])
print(str(v).lower() if isinstance(v,bool) else "" if v is None else v)' "$1"
}
nwin() { msg windows | python3 -c 'import json,sys; print(len(json.load(sys.stdin)["windows"]))'; }
run() { xdotool type --delay 15 -- "$1"; sleep 0.3; }
is() { expect "$1" "$2" st "$3"; }

start_comp a
app=""
start() {
    env WAYLAND_DISPLAY="$sock" "$editor" "$@" >>"$out/edit.log" 2>&1 &
    app=$!
    for _ in $(seq 100); do dbg state >/dev/null 2>&1 && [[ $(nwin) -ge 1 ]] && break; sleep 0.05; done
    sleep 0.8
}
export NEXUS_EDITOR_PRINT_TO=$t/print.pdf
start "$t/main.rs"
expect "app id" org.nexusos.TextEditor field 1 app_id
echo "   first frame after $(dbg stats | python3 -c 'import json,sys;s=json.load(sys.stdin);print(s["first_draw_ms"],"ms, PSS",s["pss_kb"]//1024,"MB")')"
is "opened" "['main.rs']" 'a["tabs"]'
is "language" Rust 'a["language"]'
is "start" "1 1" 'str(a["line"]) + " " + str(a["column"])'
shot code-dark
# Idle means no frames.
sleep 1; before=$(stat_of frames); sleep 3; frames=$(($(stat_of frames) - before))
echo "   idle 3 s: $frames frames"
((frames <= 1)) || fail "draws while idle"

key ctrl+g; run 2; key Return; is "go to line" 2 'a["line"]'
key End; key Return; run 'let x = 1;'; is "typed with indent" true '"\n    let x = 1;\n" in a["text"]'
is "unsaved" true 'a["unsaved"]'
key ctrl+z; is "undo by words" false '"let x = 1;" in a["text"]'
for _ in $(seq 6); do key ctrl+z; done; is "undone to the start" false 'a["unsaved"]'
key ctrl+y; key ctrl+y; is "redo" true 'a["unsaved"]'
for _ in $(seq 6); do key ctrl+z; done

key ctrl+f; run 'main'; is "found" 1 'a["find"]["count"]'
key Escape; is "find closed" "" 'a["find"]'
key ctrl+h; run 'greet'; key Tab; run 'welcome'; key ctrl+Return; is "replaced all" true '"// welcome" in a["text"]'
shot find-dark
key Escape; key ctrl+z; is "undone replace" true '"// greet" in a["text"]'
key ctrl+Home; key ctrl+d; key ctrl+d; is "two cursors" true 'a["selected"] >= 2'
key Escape; key ctrl+End; is "end" 7 'a["line"]'

key ctrl+s; is "saved" false 'a["unsaved"]'
key ctrl+p; for _ in $(seq 50); do [[ -s $t/print.pdf ]] && break; sleep 0.1; done
expect "printed to pages" "%PDF" head -c 4 "$t/print.pdf"
key ctrl+o; sleep 0.3; run "$t/dos.txt"; key Return; sleep 0.5
is "second tab" "['main.rs', 'dos.txt']" 'a["tabs"]'
is "line ends" CRLF 'a["eol"]'
key ctrl+Tab; is "next tab by keys" 0 'a["active"]'
key ctrl+shift+Tab; is "and back" 1 'a["active"]'
key ctrl+End; run 'three'; key Return; key ctrl+s; sleep 0.5
expect "line ends kept" "6f 6e 65 0d 0a 74 77 6f 0d 0a 74 68 72 65 65 0d 0a" bash -c "od -An -tx1 '$t/dos.txt' | xargs"

# Changed outside with nothing unsaved: read again.
printf 'new\r\n' >"$t/dos.txt"; sleep 1.5
is "reloaded" true 'a["text"] == "new\n"'
# Changed outside with something unsaved: asked, with the difference.
key ctrl+End; run 'mine'; printf 'theirs\r\n' >"$t/dos.txt"; sleep 1.5
shot changed-dark
# The marked answer is to keep what was typed.
key Return

# Text never saved comes back after a crash.
key ctrl+t; run 'do not lose me'; sleep 2.6
kill -9 "$app"; wait "$app" 2>/dev/null || true; sleep 0.3
start
is "tabs return" 3 'len(a["tabs"])'
echo "   after restart: $(st 'a["tabs"][a["active"]] + " | " + a["text"][:40]')"
is "text returns" true '"do not lose me" == a["text"] and a["unsaved"]'
expect "state files are private" "" find "$XDG_STATE_HOME/nexus-edit" -type f ! -perm 600

# Closing the window keeps unsaved tabs.
key ctrl+q; for _ in $(seq 50); do kill -0 "$app" 2>/dev/null || break; sleep 0.1; done
printf '[appearance]\ndark = false\n' >"$XDG_CONFIG_HOME/nexus/settings.toml"
start "$t/main.rs"
is "kept and not twice" 1 'a["tabs"].count("main.rs")'
is "asked file shown" main.rs 'a["tabs"][a["active"]]'
sleep 1; shot code-light
echo "   editing: PSS $(dbg stats | python3 -c 'import json,sys;print(json.load(sys.stdin)["pss_kb"]//1024)') MB"
kill "$app"; wait "$app" 2>/dev/null || true
stop_comp
pass "editor"
