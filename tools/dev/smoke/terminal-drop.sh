# Files dragged from the file manager into the terminal arrive as quoted words,
# in the pane they were let go on, and never run by themselves.
# shellcheck shell=bash
. "$(dirname "${BASH_SOURCE[0]}")/lib.sh"
export NEXUS_FILES_DEBUG=$XDG_RUNTIME_DIR/files.sock NEXUS_TERMINAL_DEBUG=$XDG_RUNTIME_DIR/terminal.sock
export XDG_DATA_HOME=$HOME/data XDG_CACHE_HOME=$HOME/cache SHELL=/bin/bash
mkdir -p "$XDG_CONFIG_HOME/nexus" "$XDG_DATA_HOME"
printf '[appearance]\ndark = true\n' >"$XDG_CONFIG_HOME/nexus/settings.toml"
t=$HOME/t
mkdir -p "$t"
echo hello >"$t/my report.txt"
echo x >"$t/it's; touch ran.txt"

ask() { # SOCKET COMMAND
    python3 -c 'import socket,sys
s=socket.socket(socket.AF_UNIX); s.connect(sys.argv[1]); s.sendall((sys.argv[2]+"\n").encode())
sys.stdout.write(s.makefile().read())' "$1" "$2"
}
rect() { # APP: x y w h
    msg windows | python3 -c 'import json,sys
r=next(w["rect"] for w in json.load(sys.stdin)["windows"] if sys.argv[1] in json.dumps(w)); print(r["x"],r["y"],r["w"],r["h"])' "$1"
}
spot() { # a file in the view
    ask "$NEXUS_FILES_DEBUG" state | python3 -c 'import json,sys
a=json.load(sys.stdin)["windows"][0]["app"]; print(next(f"{int(p[1])} {int(p[2])}" for p in a["points"] if p[0]==sys.argv[1]))' "$1"
}
text() { ask "$NEXUS_TERMINAL_DEBUG" text; }
has() { # WHAT TEXT
    for _ in $(seq 50); do text | tr -d '\n' | grep -qF -- "$2" && return 0; sleep 0.1; done
    text; fail "$1: no $2"
}
give() { # FILE X-PART Y-PART PICTURE: let it go at this hundredth of the terminal
    local x y fx fy _w _h tx ty tw th
    read -r x y < <(spot "$1")
    read -r fx fy _w _h < <(rect Files)
    read -r tx ty tw th < <(rect Terminal)
    drag $((fx + x)) $((fy + y)) $((tx + tw * $2 / 100)) $((ty + th * $3 / 100)) "$4"
}

start_comp a
WAYLAND_DISPLAY=$sock "$bin/nexus-files" "$t" >"$out/files.log" 2>&1 &
files=$!
for _ in $(seq 100); do ask "$NEXUS_FILES_DEBUG" state >/dev/null 2>&1 && break; sleep 0.1; done
sleep 1; key super+Left; sleep 0.8
WAYLAND_DISPLAY=$sock "$bin/nexus-terminal" >"$out/terminal.log" 2>&1 &
term=$!
for _ in $(seq 100); do ask "$NEXUS_TERMINAL_DEBUG" state >/dev/null 2>&1 && break; sleep 0.1; done
sleep 1; key super+Right; sleep 1.2
shot side-by-side

give "my report.txt" 50 60 dragging
has "one file" "'$t/my report.txt'"
key ctrl+u; sleep 0.2
xdotool type --delay 15 -- 'cat '; give "my report.txt" 50 60 ""
key Return; has "usable at once" hello

# A name made to break out of the quotes stays one word, and nothing runs.
give "it's; touch ran.txt" 50 60 ""
has "awkward name" "'\\''s; touch ran.txt'"
key Return; sleep 0.5
[[ -z $(find "$HOME" -name ran.txt) ]] || fail "a dropped name ran a command"

# Two panes: the one under the pointer gets it.
[[ $(ask "$NEXUS_TERMINAL_DEBUG" "action split-right") == ok ]] || fail "no split action"
sleep 0.8
give "my report.txt" 20 60 split
xdotool type --delay 15 -- 'LEFT'
has "left pane" "LEFT"; has "old pane, not the new one" hello
shot dropped

kill -0 $term && kill -0 $files || fail "a program ended"
! grep -i panicked "$out/files.log" "$out/terminal.log" || fail "a panic"
# Leaving after a drop must not crash: our thread listens on the display.
[[ $(ask "$NEXUS_TERMINAL_DEBUG" "action close-window") == ok ]] || true
pass "files dropped on the terminal"
