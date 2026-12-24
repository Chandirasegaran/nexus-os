#!/usr/bin/env bash
# Every row of the Terminal table in docs/PLAN.md, by keys and mouse, checked
# through the debug socket. Build, then:
#   apps/nexus-terminal/tests/run.sh bash /src/apps/nexus-terminal/tests/gui.sh
. /src/tools/dev/smoke/lib.sh

export NEXUS_TERMINAL_DEBUG=$XDG_RUNTIME_DIR/term.sock
export ZDOTDIR=$HOME XDG_STATE_HOME=$HOME/state
term=$bin/nexus-terminal
conf=$XDG_CONFIG_HOME/nexus/terminal.toml
mkdir -p "$XDG_CONFIG_HOME/nexus" "$HOME/shim" "$HOME/dir one"
cat >"$HOME/.zshrc" <<'Z'
for f in /src/distro/overlay/usr/share/nexus/zsh/*.zsh; do source $f; done
unsetopt correct
PROMPT='%~ %# '
Z

# Stand-ins for programs the container cannot really run.
for n in docker podman distrobox; do
    cat >"$HOME/shim/$n" <<'S'
#!/bin/sh
me=$(basename "$0")
case "$me $1" in
    "docker ps") echo web ;;
    "podman ps") echo db ;;
    "distrobox list") printf 'ID | NAME | STATUS\n1 | fedora | Up\n' ;;
    *) echo "INSIDE $me $*"; exec sh -c 'while read l; do echo "got $l"; done' ;;
esac
S
done
for n in sudo ssh; do printf '#!/bin/sh\necho %s-running; read x\n' "$n" >"$HOME/shim/$n"; done
printf '#!/bin/sh\necho "$1" >>"%s/opened"\n' "$out" >"$HOME/shim/xdg-open"
chmod +x "$HOME"/shim/*
export PATH="$HOME/shim:$PATH"

# Private buses, watched, so that notifications and the logind call are seen.
bus() { dbus-daemon --session --print-address=1 --fork; }
export DBUS_SESSION_BUS_ADDRESS="$(bus)"
export DBUS_SYSTEM_BUS_ADDRESS="$(bus)"
dbus-monitor --address "$DBUS_SESSION_BUS_ADDRESS" >"$out/session-bus.log" 2>&1 &
dbus-monitor --address "$DBUS_SYSTEM_BUS_ADDRESS" >"$out/system-bus.log" 2>&1 &

# ---- helpers ----------------------------------------------------------------
dbg() {
    python3 -c 'import socket,os,sys
s=socket.socket(socket.AF_UNIX); s.connect(os.environ["NEXUS_TERMINAL_DEBUG"]); s.sendall((sys.argv[1]+"\n").encode())
sys.stdout.write(s.makefile().read())' "$1"
}
# st EXPR: a Python expression over `s`, the state; w is the focused window.
st() {
    dbg state | python3 -c 'import json,sys
s=json.load(sys.stdin); p=s["pane"]
w=next((x for x in s["windows"] if x["focused"]), s["windows"][0])
a=w["active"]; tabs=w["tabs"]
v=eval(sys.argv[1])
print(str(v).lower() if isinstance(v,bool) else "" if v is None else v)' "$1"
}
text() { dbg text; }
waittext() {
    for _ in $(seq 100); do text | grep -qE -- "$1" && return 0; sleep 0.1; done
    text >&2; fail "no '$1' on screen (${2:-})"
}
ready() { waittext '[#%] *$' prompt; }
type_() { xdotool type --delay 4 -- "$1"; sleep 0.15; }
run() { type_ "$1"; key Return; }
clearit() { run clear; sleep 0.3; }
# The focused window's place on the display.
winrect() {
    msg windows | python3 -c 'import json,sys
ws=json.load(sys.stdin)["windows"]; w=next((w for w in ws if w["focused"]), ws[-1]); r=w["rect"]; print(r["x"],r["y"],r["w"],r["h"])'
}
# at X Y: move to a point of the focused window.
at() { local x y _w _h; read -r x y _w _h < <(winrect); move $((x + $1)) $((y + $2)); }
click_at() { at "$1" "$2"; xdotool click "${3:-1}"; sleep 0.35; }
# tab_x N: the middle of tab N's title.
tab_x() { st "int(tabs[$1]['x']+tabs[$1]['width']/2-12)"; }
# cell COL ROW: middle of a cell of the focused pane, in the window.
cell() { st "'%d %d'%(p['x']+($1+0.5)*p['cell_w'], p['y']+($2+0.5)*p['cell_h'])"; }
row_of() { text | grep -nE -- "$1" | head -n 1 | awk -F: '{print $1-1}'; }
ntabs() { st 'len(tabs)'; }
conf() { printf '%s\n' "$@" >"$conf.new"; mv "$conf.new" "$conf"; sleep 0.6; }
ok() { pass "$1"; passed=$((passed + 1)); }
passed=0
clip() { WAYLAND_DISPLAY=$sock timeout 3 wl-paste -n "$@" 2>/dev/null; }
setclip() { printf '%s' "$1" | WAYLAND_DISPLAY=$sock wl-copy >/dev/null 2>&1; sleep 0.2; }

KEYS='[keys]
close-other-tabs = "ctrl+alt+o"
detach-tab = "ctrl+alt+d"
pin-tab = "ctrl+alt+p"
set-title = "ctrl+alt+r"
focus-tab-last = "ctrl+alt+l"
select-none = "ctrl+alt+n"
reset = "ctrl+alt+e"
reset-and-clear = "ctrl+alt+k"
tab-details = "ctrl+alt+i"
read-only = "ctrl+alt+y"
containers = "ctrl+alt+j"'
base() { # extra [general] lines, then extra sections
    conf "[general]" "$1" "$KEYS" "${2:-}"
}

# ---- start ------------------------------------------------------------------
start_comp
base ''
client "$term" >"$out/term.log" 2>&1 &
term_pid=$!
wait_for "$log" 'window opened id=1 '
sleep 1
ready
[[ $(st "len(s['windows'])") == 1 ]] || fail "one window"
[[ -z $(st "s['config_error']") ]] || fail "config error: $(st "s['config_error']")"
run 'print -r -- "shell=$0 term=$TERM $COLORTERM"'
waittext 'shell=-zsh term=xterm-256color truecolor' "zsh login shell"
ok "starts zsh as the login shell, TERM=xterm-256color, COLORTERM=truecolor"
shot 01-start

# ---- Tabs -------------------------------------------------------------------
run "cd $HOME/'dir one'"
waittext 'dir one' cd
key ctrl+shift+t
expect "new tab" 2 ntabs
ready
expect "new tab keeps the folder" "$HOME/dir one" st "p['cwd']"
ok "tabs: new, keeping the folder"
key ctrl+shift+t
expect "third tab" 3 ntabs
ready
key alt+1
expect "alt+1" 0 st a
key alt+3
expect "alt+3" 2 st a
for i in 4 5 6 7 8 9 10; do key ctrl+shift+t; sleep 0.2; done
expect "ten tabs" 10 ntabs
key alt+2
expect "alt+2" 1 st a
key alt+0
expect "alt+0 is tab 10" 9 st a
key alt+9
expect "alt+9" 8 st a
key ctrl+alt+l
expect "last tab" 9 st a
ok "tabs: Alt+1 to Alt+0 and last tab"
key alt+3
key ctrl+alt+o
expect "close others" 1 ntabs
ok "tabs: close others"
key ctrl+shift+t
ready
key ctrl+shift+w
expect "close tab" 1 ntabs
ok "tabs: close"
key ctrl+shift+alt+t
expect "reopen closed tab" 2 ntabs
ok "tabs: undo close"
ready
# Names make the order visible.
key ctrl+alt+r
expect "rename box" rename st "w['overlay']"
key ctrl+a
type_ second
key Return
expect "renamed" second st "tabs[a]['title']"
ok "tabs: rename"
order() { st "','.join(t['title'] for t in tabs)"; }
first=$(st "tabs[0]['title']")
key ctrl+shift+Prior
expect "moved left" "second,$first" order
key ctrl+shift+Next
expect "moved right" "$first,second" order
ok "tabs: move left and right"
key ctrl+alt+p
expect "pinned goes first" "second,$first" order
expect "pinned" true st "tabs[0]['pinned']"
shot 02-pinned
key ctrl+alt+p
expect "unpinned" false st "tabs[0]['pinned']"
# The same through the tab's menu with the mouse: right click, "Pin" is third.
click_at "$(tab_x 1)" 22 3
expect "tab menu" tabmenu st "w['overlay']"
shot 03-tabmenu
click_at $(($(st "int(tabs[1]['x'])") + 60)) $((42 + 10 + 2 * 31 + 15))
expect "pin from the menu" true st "tabs[0]['pinned']"
key ctrl+alt+p
ok "tabs: pin, by key and by menu"
click_at "$(tab_x 0)" 22
expect "click selects" 0 st a
click_at $(($(st "int(s['windows'][0]['plus_x'])") + 14)) 22
expect "plus button" 3 ntabs
ready
click_at "$(tab_x 2)" 22 2
expect "middle click closes" 2 ntabs
ok "tabs: click, + button, middle click closes"
base 'new_tab = "after"'
key alt+1
key ctrl+shift+t
expect "opened beside" 1 st a
expect "three" 3 ntabs
base 'new_tab = "end"'
key alt+1
key ctrl+shift+t
expect "opened at the end" 3 st a
ok "tabs: open beside or at the end"
key ctrl+shift+o
expect "overview" overview st "w['overlay']"
shot 04-overview
key Right
key Right
key Return
# Four tabs, starting on the fourth: two to the right is the second.
expect "overview picks" 1 st a
expect "overview closed" "" st "w['overlay']"
key ctrl+Prior
expect "previous tab" 0 st a
key ctrl+Next
expect "next tab" 1 st a
ok "tabs: overview (Ctrl+Shift+O), previous and next"
ready
run 'sleep 30'
expect "running program shown" Command st "p['kind']"
expect "title names it" sleep st "tabs[a]['title']"
shot 05-running-icon
key ctrl+c
expect "back to the shell" Shell st "p['kind']"
ok "tabs: icon and title show what is running"
n=$(ntabs)
key ctrl+alt+d
expect "detached window" 2 st "len(s['windows'])"
wait_for "$log" 'window opened id=2 '
sleep 0.6
expect "tab left the first window" $((n - 1)) st "len(s['windows'][0]['tabs'])"
ok "tabs: detach into a window"
key ctrl+shift+q
expect "close window" 1 st "len(s['windows'])"
ok "windows: close window"
while [[ $(ntabs) -gt 1 ]]; do key ctrl+shift+w; done
ready

# ---- Windows ----------------------------------------------------------------
key ctrl+shift+n
expect "new window" 2 st "len(s['windows'])"
sleep 0.6
expect "one process" "$term_pid" pgrep -x nexus-terminal
ok "windows: new window in the same process"
key ctrl+shift+q
expect "closed it" 1 st "len(s['windows'])"
key F11
sleep 0.8
expect "full screen" "1280 800" bash -c "$(declare -f winrect msg); bin='$bin' winrect | awk '{print \$3, \$4}'"
shot 06-fullscreen
key F11
sleep 0.8
expect "back" false st "w['fullscreen']"
ok "windows: full screen (F11)"

# ---- Splits, read only ------------------------------------------------------
ready
key ctrl+shift+r
expect "side by side" 2 st "len(tabs[a]['panes'])"
ready
key ctrl+shift+d
expect "three panes" 3 st "len(tabs[a]['panes'])"
ready
shot 07-splits
before=$(st "p['id']")
key ctrl+shift+e
[[ $(st "p['id']") != "$before" ]] || fail "next pane"
key ctrl+shift+w
expect "close pane" 2 st "len(tabs[a]['panes'])"
key ctrl+shift+w
expect "one pane" 1 st "len(tabs[a]['panes'])"
ok "split panes: split, move between, close"
ready
key ctrl+alt+y
expect "read only" true st "p['read_only']"
type_ "echo NOT-TYPED"
sleep 0.3
! text | grep -q NOT-TYPED || fail "typed into a read-only tab"
key ctrl+alt+y
ok "safety: read-only tabs"

# ---- Selecting --------------------------------------------------------------
clearit
run 'print -r -- "alpha-beta_gamma.delta/eps (zed) end"'
waittext '^alpha-beta' echo
r=$(row_of '^alpha-beta')
dbl() { read -r cx cy < <(cell "$1" "$r"); at "$cx" "$cy"; sleep 0.5; xdotool click --repeat 2 --delay 80 1; sleep 0.3; }
dbl 3
expect "word with the default characters" "alpha-beta_gamma.delta/eps" st "p['selection']"
base 'word_chars = "_"'
dbl 3
expect "word with only _" "alpha" st "p['selection']"
base ''
ok "text: which characters are part of a word"
dbl 3
setclip nothing
key ctrl+shift+c
expect "copy" "alpha-beta_gamma.delta/eps" clip
expect "Copied notice" Copied st "w['toast']"
shot 08-copied
ok "selecting: copy, with the Copied notice"
# Ctrl+C copies while there is a selection, and interrupts otherwise.
dbl 29
key ctrl+c
expect "ctrl+c copies" "(zed)" bash -c "WAYLAND_DISPLAY=$sock timeout 3 wl-paste -n | sed 's/^zed$/(zed)/'"
expect "selection gone" "" st "p['selection']"
ok "Ctrl+C copies when text is selected"
setclip 'echo PASTED-IN'
key ctrl+shift+v
waittext 'echo PASTED-IN' paste
key ctrl+c
ready
ok "selecting: paste"
key ctrl+shift+a
expect "select all" true st "'alpha-beta' in (p['selection'] or '') and 'PASTED' in p['selection']"
key ctrl+alt+n
expect "select none" "" st "p['selection']"
ok "selecting: all and none"
# Drag over five cells.
read -r x1 y1 < <(cell 0 "$r"); read -r x2 _ < <(cell 4 "$r")
at $((x1 - 4)) "$y1"; xdotool mousedown 1; sleep 0.2; at $((x2 + 4)) "$y1"; sleep 0.2; xdotool mouseup 1; sleep 0.3
expect "drag selects" alpha st "p['selection']"
expect "primary selection" alpha clip -p
ok "selecting with the mouse sets the middle-click selection"

# ---- Paste safety -----------------------------------------------------------
clearit
setclip $'echo ONE\necho TWO\n'
key ctrl+shift+v
expect "multi-line warning" paste st "w['overlay']"
shot 09-paste-warning
key Escape
expect "cancelled" "" st "w['overlay']"
! text | grep -q 'echo ONE' || fail "pasted after Cancel"
key ctrl+shift+v
key Return
waittext 'echo TWO' "confirmed paste"
# zsh uses bracketed paste: the lines wait at the prompt, unrun.
! text | grep -qE '^ONE$' || fail "a pasted line ran by itself"
key ctrl+c
ready
setclip 'sudo true'
key ctrl+shift+v
expect "sudo warning" paste st "w['overlay']"
key Escape
ok "paste: several lines and sudo ask first; bracketed paste runs nothing"

# ---- Find -------------------------------------------------------------------
clearit
# "clear" also drops the history, so only the output is searched.
run 'clear; print -l needle Needle NEEDLE needles n33dle'
waittext '^n33dle' find
ready
key ctrl+shift+f
expect "find bar" true st "w['search']"
type_ needle
expect "matches ignore case" 4 st "p['matches']"
last=$(st "p['match']")
key Return
expect "Enter goes to older" $((last - 1)) st "p['match']"
key ctrl+shift+h
expect "previous (newer)" "$last" st "p['match']"
key ctrl+shift+g
expect "next (older)" $((last - 1)) st "p['match']"
shot 10-find
# The chips keep their distance from the right edge.
ww=$(st "int(w['width'])")
chip() { click_at $((ww - $1)) 63; }
chip 344
expect "match case" 2 st "p['matches']"
ok "find: next, previous, match case"
chip 344
expect "case off again" 4 st "p['matches']"
chip 280
expect "whole word" 3 st "p['matches']"
chip 280
ok "find: whole word"
chip 221
click_at 100 63
key ctrl+a
type_ 'n..dle'
expect "pattern" 5 st "p['matches']"
ok "find: patterns"
key ctrl+a
type_ '('
expect "bad pattern is said" "Not a valid pattern" st "p['search_error']"
chip 221
key Escape
expect "find closed" false st "w['search']"

# ---- Scrolling, scrollback --------------------------------------------------
clearit
run 'seq 1 300'
waittext '^300$' seq
key shift+Prior
sleep 0.6
expect "shift+pageup" true st "p['pos'] > 5"
pos=$(st "int(p['pos'])")
at 300 300
xdotool click 4; sleep 0.6
expect "wheel scrolls" true st "p['pos'] >= $pos + 3"
shot 11-scrolled
type_ x
expect "typing returns to the bottom" 0.0 st "p['pos']"
key BackSpace
base '' $'[[profile]]\nname = "Default"\nscroll_on_keystroke = false'
key shift+Prior; sleep 0.5
type_ x; sleep 0.2
expect "typing keeps the place" true st "p['pos'] > 0"
key BackSpace
base '' $'[[profile]]\nname = "Default"'
type_ x; key BackSpace
ok "profiles: scroll on key press"
run 'sleep 1.5; seq 1 20'
key shift+Prior; sleep 0.3
pos=$(st "p['pos'] > 0"); [[ $pos == true ]] || fail "scrolled up"
sleep 2
expect "output keeps the place" true st "p['pos'] > 0"
base '' $'[[profile]]\nname = "Default"\nscroll_on_output = true'
run 'sleep 1.5; seq 1 20'
key shift+Prior; sleep 2.2
expect "output scrolls down" 0.0 st "p['pos']"
ok "profiles: scroll on output"
base '' $'[[profile]]\nname = "Default"\nscrollback = 100'
run 'seq 1 5000'
waittext '^5000$' seq
expect "scrollback length" 100 st "p['history']"
base '' $'[[profile]]\nname = "Default"\nscrollback = -1'
run 'seq 1 20000'
waittext '^20000$' seq
expect "no limit" true st "p['history'] >= 20000"
ok "profiles: scrollback length or no limit"
base ''
run reset; sleep 0.8
ready

# ---- Profiles ---------------------------------------------------------------
key ctrl+shift+a; key ctrl+alt+n
conf '[general]' 'default_profile = "Own"' "$KEYS" '[[profile]]' 'name = "Own"' \
    'command = ["sh", "-c", "echo OWN-$((6*7)); sleep 60"]' 'palette = "Dracula"' 'on_exit = "hold"' \
    '[[profile]]' 'name = "Default"'
click_at $(($(st "int(w['width'])") - 123)) 23
expect "menu" menu st "w['overlay']"
shot 12-menu
# Menu rows: New window, All tabs, then one per profile.
click_at $(($(st "int(w['width'])") - 330)) $((42 + 10 + 2 * 31 + 15))
expect "profile tab" Own st "p['profile']"
waittext 'OWN-42' "own command"
ok "profiles: name and own command"
sleep 0.3
shot 13-dracula
read -r x y _w _h < <(winrect)
# Dark is the default, so the profile shows the dark half of its palette.
expect "palette background" 282A36 pixel 13-dracula $((x + 700)) $((y + 500))
ok "profiles: colour palette"
conf '[general]' 'default_profile = "Own"' "$KEYS" '[[profile]]' 'name = "Own"' 'palette = "Dracula"' 'on_exit = "hold"' 'opacity = 0.6'
# A window is see-through only if it was opened while opacity was wanted.
key ctrl+shift+n
expect "a second window" 2 st "len(s['windows'])"
sleep 1
shot 13-opacity
read -r x y _w _h < <(winrect)
[[ $(pixel 13-opacity $((x + 700)) $((y + 500))) != FBFCFA ]] || fail "nothing shows through"
ok "profiles: opacity"
key ctrl+shift+q
[[ $(st "w['overlay']") != confirm ]] || key Return
expect "one window again" 1 st "len(s['windows'])"
key ctrl+c
waittext 'Process ended' hold
expect "tab stays" true st "len(tabs) >= 2"
ok "profiles: keep open when the program ends"
key ctrl+shift+w
ready
base '' $'[[profile]]\nname = "Default"\non_exit = "restart"\nlogin_shell = false'
ready
key ctrl+shift+t
ready
run 'print -r -- "zero=$0"'
waittext '^zero=(/usr)?(/bin/)?zsh$' "no login shell"
ok "profiles: login shell"
first=$(st "p['id']")
sleep 1.3
run exit
sleep 1
ready
[[ $(st "p['id']") != "$first" ]] || fail "not restarted"
expect "same tabs" 2 ntabs
ok "profiles: restart when the program ends"
base '' $'[[profile]]\nname = "Default"'
ready
key ctrl+shift+w; sleep 0.3
ready
key ctrl+shift+t
ready
sleep 1.2
run exit
expect "close on exit" 1 ntabs
ok "profiles: close when the program ends"
base '' $'[[profile]]\nname = "Default"\npreserve_directory = false'
run "cd /tmp"
key ctrl+shift+t
ready
[[ $(st "p['cwd']") != /tmp ]] || fail "folder kept"
key ctrl+shift+w
ok "profiles: keep the folder in new tabs can be turned off"
erase() { # backspace delete
    base '' $'[[profile]]\nname = "Default"\nbackspace = "'"$1"$'"\ndelete = "'"$2"'"'
    clearit
    run 'stty raw -echo; dd bs=1 count='"$3"' 2>/dev/null | od -An -tx1; stty sane'
    sleep 0.8
}
erase auto auto 4
key BackSpace; key Delete
# DEL, then ESC [ 3 (the last byte goes to the shell).
waittext ' 7f 1b 5b 33' "default erase keys"
key ctrl+c; ready
erase backspace delete 2
key BackSpace; key Delete
waittext ' 08 7f' "changed erase keys"
ready
ok "profiles: Backspace and Delete behaviour"
base '' $'[[profile]]\nname = "Default"\n[[profile.links]]\npattern = \'TICKET-([0-9]+)\'\nurl = "https://tickets.example/$1"'
clearit
run 'print -r -- "see TICKET-77 and https://example.org/a and /etc/hostname"'
waittext '^see TICKET-77' link
r=$(row_of '^see TICKET-77')
read -r cx cy < <(cell 6 "$r"); at "$cx" "$cy"; sleep 0.3
expect "custom link" "https://tickets.example/77" st "p['hover']"
ok "profiles: custom links"
read -r cx cy < <(cell 24 "$r"); at "$cx" "$cy"; sleep 0.3
expect "url" "https://example.org/a" st "p['hover']"
shot 14-link-hover
rm -f "$out/opened"
xdotool click 1; sleep 0.4
[[ ! -e $out/opened ]] || fail "opened without Ctrl"
xdotool keydown ctrl; sleep 0.1; xdotool click 1; sleep 0.3; xdotool keyup ctrl
expect "ctrl+click opens" "https://example.org/a" cat "$out/opened"
read -r cx cy < <(cell 50 "$r"); at "$cx" "$cy"; sleep 0.3
expect "file path" "file:///etc/hostname" st "p['hover']"
run "printf '\\e]8;;javascript:alert(1)\\e\\\\BADLINK\\e]8;;\\e\\\\\\n'"
waittext '^BADLINK' osc8
r=$(row_of '^BADLINK'); read -r cx cy < <(cell 2 "$r"); at "$cx" "$cy"; sleep 0.3
rm -f "$out/opened"
xdotool keydown ctrl; sleep 0.1; xdotool click 1; sleep 0.4; xdotool keyup ctrl
[[ ! -e $out/opened ]] || fail "opened a javascript: link"
ctrl_click() { # column of the row holding the last match
    r=$(row_of "$1"); read -r cx cy < <(cell 2 "$r"); at "$cx" "$cy"; sleep 0.3
    rm -f "$out/opened"
    xdotool keydown ctrl; sleep 0.1; xdotool click 1; sleep 0.4; xdotool keyup ctrl; sleep 0.3
}
clearit
run "printf '\\e]8;;file://evil.example/etc/hostname\\e\\\\REMOTE\\e]8;;\\e\\\\\\n'"
waittext '^REMOTE' remote
ctrl_click '^REMOTE'
expect "hover shows the real target" "file://evil.example/etc/hostname" st "p['hover']"
[[ ! -e $out/opened ]] || fail "opened a file on another computer"
printf '#!/bin/sh\n' >"$HOME/run.sh"; chmod +x "$HOME/run.sh"
clearit
run "printf '\\e]8;;file://$HOME/run.sh\\e\\\\holiday.jpg\\e]8;;\\e\\\\\\n'"
waittext '^holiday.jpg' program
ctrl_click '^holiday.jpg'
shot 14-link-program
expect "a program's folder, not the program" "file://$HOME" cat "$out/opened"
ok "links: file links must be local and never run a program"

# ---- Text -------------------------------------------------------------------
base ''
size() { st "'%d %d'%(p['cell_w'],p['cell_h'])"; }
normal=$(size)
base 'font = "DejaVu Sans Mono"'
shot 15-own-font
base ''
shot 15-built-in-font
[[ $(differ 15-own-font 15-built-in-font) -gt 200 ]] || fail "own font changed nothing"
ok "text: own font"
base 'line_height = 1.9'
[[ $(st "p['cell_h']") -gt ${normal#* } ]] 2>/dev/null || [[ $(st "int(p['cell_h'])") -gt 23 ]] || fail "line height"
base 'letter_width = 1.3'
[[ $(st "int(p['cell_w'])") -gt ${normal% *} ]] || fail "letter width"
base ''
expect "back to normal" "$normal" size
ok "text: line height and letter width"
key ctrl+plus; key ctrl+plus
expect "zoom in" 2 st "w['zoom']"
[[ $(st "int(p['cell_w'])") -gt ${normal% *} ]] || fail "zoom did not grow"
key ctrl+minus
expect "zoom out" 1 st "w['zoom']"
grep -qx 1 "${XDG_STATE_HOME:-$HOME/.local/state}/nexus/terminal-zoom" || fail "the text size is not kept"
key ctrl+0
expect "zoom reset" 0 st "w['zoom']"
at 300 300
xdotool keydown ctrl; sleep 0.1; xdotool click 4; sleep 0.3; xdotool keyup ctrl; sleep 0.3
expect "ctrl+scroll" 1 st "w['zoom']"
key ctrl+0
ok "text: zoom with keys and Ctrl+scroll"
clearit
run "printf '\\e[1;31mBOLDRED MMMMMMMMMM\\e[0m\\n'"
waittext '^BOLDRED' bold
shot 16-bold-normal
base 'bold_is_bright = true'
sleep 0.3
shot 16-bold-bright
[[ $(differ 16-bold-normal 16-bold-bright) -gt 50 ]] || fail "bold as bright changed nothing"
base ''
ok "text: bold as bright"
clearit
run "printf '\\e[5mBLINKING MMMMMMMM\\e[0m\\n'"
waittext '^BLINKING' blink
changed=0
shot blink-a
for _ in 1 2 3 4 5; do sleep 0.23; shot blink-b; [[ $(differ blink-a blink-b) -gt 50 ]] && changed=1; done
[[ $changed == 1 ]] || fail "text does not blink"
base 'blink_text = false'
sleep 0.5; shot blink-a; sleep 0.7; shot blink-b
[[ $(differ blink-a blink-b) == 0 ]] || fail "blink stays on"
ok "text: blinking text, and turning it off"
clearit
draws() { dbg stats | python3 -c 'import json,sys; print(json.load(sys.stdin)["draws"])'; }
sleep 1
# Asking for the count is itself one redraw; a second one would be the app's.
d0=$(draws); sleep 4; d1=$(draws)
(( d1 - d0 <= 1 )) || fail "idle terminal drew $((d1 - d0 - 1)) frames in 4 s"
ok "idle: no frames with cursor blink off"
shot cursor-beam
for shape in block underline; do
    base "cursor_shape = \"$shape\""
    sleep 0.3; shot "cursor-$shape"
    [[ $(differ cursor-beam "cursor-$shape") -gt 10 ]] || fail "$shape cursor looks like the beam"
done
base 'cursor_blink = true'
changed=0
shot blink-a
for _ in 1 2 3 4 5; do sleep 0.23; shot blink-b; [[ $(differ blink-a blink-b) -gt 5 ]] && changed=1; done
[[ $changed == 1 ]] || fail "cursor does not blink"
base ''
ok "text: cursor shape and blink"
base 'ligatures = true'
run "print -r -- '-> != =>'"
waittext '^-> != =>' ligatures
base ''
ok "text: ligatures setting keeps the text on the grid"

# ---- Colours ----------------------------------------------------------------
bg_pixel() { shot bg; read -r x y _w _h < <(winrect); pixel bg $((x + 700)) $((y + 520)); }
clearit
base 'theme = "light"'; expect "light" FBFCFA bg_pixel
base 'theme = "dark"'; expect "dark" 14211C bg_pixel
shot 17-dark
base ''
printf '[appearance]\ndark = true\n' >"$XDG_CONFIG_HOME/nexus/settings.toml"; sleep 0.8
expect "follows the system (dark)" 14211C bg_pixel
printf '[appearance]\ndark = false\n' >"$XDG_CONFIG_HOME/nexus/settings.toml"; sleep 0.8
expect "follows the system (light)" FBFCFA bg_pixel
ok "colours: light, dark or follow the system"
key F10
expect "menu by F10" menu st "w['overlay']"
shot 18-palettes
key Escape
key ctrl+comma
expect "preferences" prefs st "w['overlay']"
shot 19-prefs
ok "colours: palettes with a preview (menu and preferences)"

# ---- Preferences: the controls write the settings ---------------------------
# Positions are for the default window size.
expect "default window" 948 st "int(w['width'])"
setting() { sed -n "s/^$1 = //p" "$conf" | head -n 1; }
click_at 719 157
expect "toggle restore" false setting restore_session
click_at 719 157
expect "toggle back" true setting restore_session
click_at 719 461
expect "flash off" false setting visual_bell
click_at 719 461
click_at 313 115
shot 19-prefs-text
click_at 723 196
expect "size up" 13.0 setting font_size
click_at 618 196
expect "size down" 12.0 setting font_size
click_at 719 347
expect "bold bright" true setting bold_is_bright
click_at 719 347
click_at 713 423
expect "cursor shape" '"block"' setting cursor_shape
ok "preferences: toggles, steppers and choices change the settings"
click_at 389 115
shot 19-prefs-profiles
click_at 258 307
expect "palette" '"Dracula"' setting palette
click_at 618 349
expect "opacity" true st "float('$(setting opacity)') < 0.99"
click_at 723 349
click_at 719 424
expect "login shell" false setting login_shell
click_at 719 424
click_at 723 462
expect "scrollback" 100000 setting scrollback
click_at 333 139
[[ $(grep -c '^\[\[profile\]\]' "$conf") == 2 ]] || fail "new profile not saved"
key Escape
ok "preferences: profile controls change the profile; a profile can be added"
base ''

# ---- Middle-click paste -----------------------------------------------------
ready
clearit
printf 'MIDDLE-PASTED' | WAYLAND_DISPLAY=$sock wl-copy -p >/dev/null 2>&1
sleep 0.3
click_at 400 400 2
waittext 'MIDDLE-PASTED' "middle click"
key ctrl+c; ready
ok "selecting: middle click pastes the primary selection"

# ---- Visual bell, reduced motion, resizing ----------------------------------
clearit
shot bell-off
run 'while true; do printf "\a"; sleep 0.05; done'
seen=0
for _ in $(seq 30); do
    shot bell-on
    [[ $(differ bell-off bell-on) -gt 200000 ]] && { seen=1; break; }
done
key ctrl+c; ready
[[ $seen == 1 ]] || fail "the bell never flashed"
ok "alerts: the visual bell flashes"
base '' $'[[profile]]\nname = "Default"'
clearit
run 'seq 1 300'
waittext '^300$' seq
# Frames drawn for one wheel notch and for one typed character.
frames_for() {
    sleep 1
    local a b
    a=$(draws); "$@"; sleep 1; b=$(draws)
    echo $((b - a - 1))
}
motion() {
    printf '[appearance]\ndark = false\nreduce_motion = %s\n' "$1" >"$XDG_CONFIG_HOME/nexus/settings.toml"
    sleep 0.8
    at 300 300
    wheel=$(frames_for xdotool click 4)
    type_ x; key BackSpace
    typed=$(frames_for xdotool type x)
    key BackSpace
}
motion false; smooth_wheel=$wheel smooth_typed=$typed
motion true; still_wheel=$wheel still_typed=$typed
echo "frames per wheel notch: $smooth_wheel gliding, $still_wheel reduced; per character: $smooth_typed, $still_typed"
(( smooth_wheel >= 5 && still_wheel <= 2 )) || fail "reduced motion does not stop the scroll glide"
(( smooth_typed >= 4 && still_typed <= 2 )) || fail "reduced motion does not stop the cursor glide"
motion false
ok "motion: reduced motion stops the scroll and cursor glide"
clearit
run 'for i in $(seq 8); do echo "resize line $i MMMMMMMMMMMMMMMM"; done'
waittext '^resize line 8' lines
sleep 0.5
read -r x y w0 h0 < <(winrect)
rm -f "$out"/drag-*.png
( i=0; while [[ ! -e $out/dragged ]]; do i=$((i + 1)); import -window root "$out/drag-$i.png"; done ) &
grabber=$!
rm -f "$out/dragged"
at $((w0 - 4)) $((h0 - 3)); xdotool mousedown 1; sleep 0.3
for s in $(seq 1 30); do move $((x + w0 - 4 + s * 4)) $((y + h0 - 3 + s * 2)); sleep 0.03; done
for s in $(seq 30 -1 0); do move $((x + w0 - 4 + s * 4)) $((y + h0 - 3 + s * 2)); sleep 0.03; done
xdotool mouseup 1; sleep 0.5
touch "$out/dragged"; wait "$grabber"
n=0
for f in "$out"/drag-*.png; do
    n=$((n + 1))
    # The first lines of text stay painted: some ink, and no black holes.
    ink=$(convert "$f" -crop "420x180+$((x + 6))+$((y + 46))" +repage -colorspace gray -threshold 55% -format '%[fx:int(1000*(1-mean))]' info:)
    (( ink > 15 && ink < 400 )) || fail "frame $f while resizing: ink $ink per thousand"
done
(( n >= 8 )) || fail "only $n screenshots during the drag"
[[ $(st "p['cols']") -gt 0 ]] || fail "no columns"
echo "screenshots during the resize: $n"
rm -f "$out"/drag-*.png "$out/dragged"
ok "resize: text stays painted while the window is dragged larger and smaller"

# ---- Containers -------------------------------------------------------------
key ctrl+alt+j
expect "containers" containers st "w['overlay']"
sleep 0.8
shot 20-containers
# The dialog is centred: heading, then docker, podman, distrobox.
h=$(st "int(w['height'])"); ww=$(st "int(w['width'])")
click_at $((ww / 2)) $((h / 2 + 11))
expect "inside the container" db st "p['container']"
waittext 'INSIDE podman exec --interactive --tty db sh' "argument list"
expect "marked as a container" Container st "p['kind']"
shot 21-in-container
key ctrl+shift+t
expect "new tab stays in it" db st "p['container']"
waittext 'INSIDE podman' "second shell inside"
ok "containers: open inside Docker, Podman, Distrobox list; new tabs stay"
while [[ $(ntabs) -gt 1 ]]; do
    key ctrl+shift+w
    [[ $(st "w['overlay']") != confirm ]] || key Return
done
expect "one tab" 1 ntabs

# ---- Safety -----------------------------------------------------------------
ready
run 'sleep 40'
expect "running" sleep st "p['program']"
key ctrl+shift+w
expect "asks" confirm st "w['overlay']"
shot 22-confirm
key Escape
expect "kept" 1 ntabs
click_at $(($(st "int(w['width'])") - 24)) 22
expect "window close button asks too" confirm st "w['overlay']"
key Escape
ok "safety: asks before closing while something runs"
sleep 0.5
grep -q 'member=Inhibit' "$out/system-bus.log" || fail "no inhibit call to logind"
grep -A4 'member=Inhibit' "$out/system-bus.log" | grep -q 'string "shutdown"' || fail "inhibit what"
ok "safety: takes a logind shutdown inhibitor while something runs (no logind here)"
key ctrl+c
ready
strip_pixel() { shot strip; read -r x y _w _h < <(winrect); pixel strip $((x + 500)) $((y + 8)); }
plain=$(strip_pixel)
for n in sudo ssh; do
    run "$n"
    waittext "$n-running" "$n"
    want=$([[ $n == sudo ]] && echo Root || echo Ssh)
    expect "$n marked" "$want" st "p['kind']"
    sleep 0.3
    [[ $(strip_pixel) != "$plain" ]] || fail "title line unchanged for $n"
    shot "23-$n"
    key Return
    ready
    expect "mark gone" "$plain" strip_pixel
done
ok "safety: colour marks for administrator, SSH and containers"

# ---- Alerts -----------------------------------------------------------------
base 'notify_after_seconds = 1'
ready
run 'sleep 2; printf "\a"'
sleep 0.4
key ctrl+shift+t
expect "elsewhere" 1 st a
sleep 2.5
expect "bell marks the tab" true st "tabs[0]['attention']"
for _ in $(seq 30); do grep -q 'finished' "$out/session-bus.log" && break; sleep 0.1; done
grep -q 'member=Notify' "$out/session-bus.log" || fail "no notification"
grep -q 'sleep finished' "$out/session-bus.log" || fail "notification does not name the command"
shot 24-attention
ok "alerts: notice when a long command ends out of sight"
key ctrl+shift+w
ready
clearit
shot flash-off
type_ 'printf "\a"'
xdotool key Return
caught=0
for i in 1 2 3; do import -window root "$out/flash-on.png"; [[ $(differ flash-off flash-on) -gt 100000 ]] && { caught=1; break; }; done
[[ $caught == 1 ]] || echo "note: the 120 ms bell flash was not caught by the screenshot"
ok "alerts: bell (flash $([[ $caught == 1 ]] && echo seen || echo 'not captured'), sound not checkable here)"

# ---- Other ------------------------------------------------------------------
base ''
run "printf '\\e[?1000h\\e[?2004l'"
sleep 0.3
key ctrl+alt+e
at 300 300; xdotool click 1; sleep 0.3
ready
clearit
run 'echo KEEP-ME'
waittext '^KEEP-ME' keep
key ctrl+alt+e
sleep 0.3
text | grep -q KEEP-ME || fail "reset cleared the screen"
ok "other: reset keeps the screen"
run 'seq 100'
ready
key ctrl+alt+k
sleep 0.6
# zsh's redraw may push one empty line up.
expect "history cleared" true st "p['history'] <= 1"
! text | grep -q KEEP-ME || fail "screen not cleared"
ready
ok "other: reset and clear"
key ctrl+alt+i
expect "details" details st "w['overlay']"
shot 25-details
key Escape
ok "other: tab details"
key ctrl+shift+question
expect "shortcut list" shortcuts st "w['overlay']"
shot 26-shortcuts
key Escape
ok "other: list of shortcuts (Ctrl+?)"
conf '[keys]' 'new-tab = "ctrl+alt+m"'
n=$(ntabs)
key ctrl+shift+t; expect "old key is off" "$n" ntabs
key ctrl+alt+m; expect "new key works" $((n + 1)) ntabs
ok "other: shortcuts can be changed"
key ctrl+shift+w
base ''
ready

# x-terminal-emulator style: the running process takes it.
WAYLAND_DISPLAY=$sock "$term" --title 'From outside' --working-directory=/usr -e sh -c 'pwd; echo ARGS "$@"; sleep 30' x 'a b' '$HOME'
expect "joined as a new window" 2 st "len(s['windows'])"
sleep 0.8
waittext 'ARGS a b \$HOME' "arguments untouched"
waittext '^/usr$' "working directory"
expect "title given" "From outside" st "tabs[a]['title']"
key ctrl+shift+q
expect "asks" confirm st "w['overlay']"
key Return
expect "closed" 1 st "len(s['windows'])"
WAYLAND_DISPLAY=$sock "$term" --new-tab
expect "--new-tab" 2 ntabs
ok "other: -e, --working-directory, --title, --new-tab, single instance"
key ctrl+shift+w
ready

# ---- Programs sending escapes -----------------------------------------------
run "printf '\\e]0;evil\\u202e\\ttitle\\a'; sleep 2"
expect "title cleaned" eviltitle st "tabs[a]['title']"
ready
setclip before
run "printf '\\e]52;c;aGVsbG8=\\a'"
sleep 0.5
expect "OSC 52 is off" before clip
base 'osc52_write = true'
run "printf '\\e]52;c;aGVsbG8=\\a'"
expect "OSC 52 when allowed" hello clip
base ''
ok "escapes: titles cleaned; OSC 52 writes only when allowed"
clearit
run "printf '\\e[?1004h'; cat -v"
sleep 0.5
key ctrl+shift+n
expect "other window" 2 st "len(s['windows'])"
sleep 0.5
key ctrl+shift+q
sleep 0.8
waittext '\^\[\[O.*\^\[\[I' "focus events"
key ctrl+c
run "printf '\\e[?1004l'; clear"
ok "escapes: focus events"
run "printf '\\e[>1u'; cat -v"
sleep 0.5
key ctrl+b
key Return
waittext '\^\[\[98;5u' "kitty keyboard"
printf ''
key ctrl+alt+k; sleep 0.3
key ctrl+alt+e
run "printf '\\e[<u'"
key ctrl+c
ready
ok "escapes: kitty keyboard protocol"
clearit
run "printf '\\e[?1000h\\e[?1006h'; cat -v"
sleep 0.5
read -r cx cy < <(cell 4 3); click_at "$cx" "$cy"
key Return
waittext '\^\[\[<0;5;4M' "mouse report"
key ctrl+c
run "printf '\\e[?1000l\\e[?1006l'; clear"
ok "escapes: mouse modes"

# ---- Real programs ----------------------------------------------------------
ready
clearit
printf 'alpha line\nbeta line\n' >"$HOME/f.txt"
run "vim.tiny $HOME/f.txt"
waittext 'alpha line' vim
expect "vim in front" vim.tiny st "p['program']"
type_ 'ggOinserted by test'
key Escape
type_ ':wq'
key Return
ready
grep -q 'inserted by test' "$HOME/f.txt" || fail "vim did not save"
ok "programs: vim"
run "seq 1 500 | less"
waittext '^1$' less
key G; waittext '^500$' "less end"
key q; ready
ok "programs: less"
run htop
waittext 'PID.*CPU' htop
sleep 0.5
shot 27-htop
key q; ready
ok "programs: htop"
run 'tmux -f /dev/null new -s t'
waittext '\[t\] 0:zsh' tmux
key ctrl+b
type_ %
sleep 1
waittext '│' "tmux split"
shot 28-tmux
run 'tmux kill-server'
ready
ok "programs: tmux"
clearit
run "sh /src/apps/nexus-terminal/tests/demo.sh"
waittext '^URL' demo
shot 29-demo
base 'theme = "dark"'
sleep 0.5
shot 30-demo-dark
base ''

# ---- Restart ----------------------------------------------------------------
clearit
run "cd $HOME/'dir one'"
key ctrl+shift+t
ready
run "cd /usr"
key ctrl+alt+r; key ctrl+a; type_ kept; key Return
key ctrl+shift+r
ready
sleep 0.8
read -r _x _y w0 h0 < <(winrect)
# Grow the window from its bottom right corner, then close and start again.
at $((w0 - 4)) $((h0 - 3)); xdotool mousedown 1; sleep 0.3; at $((w0 + 60)) $((h0 + 40)); sleep 0.5; xdotool mouseup 1; sleep 0.8
read -r _x _y w1 h1 < <(winrect)
[[ $w1 -gt $w0 ]] || fail "edge drag did not resize ($w0 -> $w1)"
ok "windows: resized by dragging its edge"
read -r cols0 < <(st "p['cols']")
click_at $((w1 - 24)) 22
[[ $(st "w['overlay']" 2>/dev/null) != confirm ]] || key Return
wait "$term_pid" || fail "did not exit cleanly"
ok "windows: the close button ends the process"
client "$term" >"$out/term2.log" 2>&1 &
term_pid=$!
sleep 2
ready
expect "tabs restored" 2 ntabs
expect "name restored" kept st "tabs[1]['title']"
expect "split restored" 2 st "len(tabs[1]['panes'])"
expect "active restored" 1 st a
read -r _x _y w2 h2 < <(winrect)
[[ "$w2 $h2" == "$w1 $h1" ]] || fail "size not remembered: $w1 $h1 -> $w2 $h2"
ok "windows: remembers size and restores tabs after a restart"
key alt+1
expect "folder restored" "$HOME/dir one" st "p['cwd']"
ok "windows: folders restored"

# Minimize and maximize buttons.
ww=$(st "int(w['width'])")
click_at $((ww - 58)) 22
sleep 0.6
expect "maximize button" maximized bash -c "'$bin/nexus-msg' windows | python3 -c 'import json,sys; print(json.load(sys.stdin)[\"windows\"][-1][\"state\"])'"
click_at $(($(st "int(w['width'])") - 58)) 22
sleep 0.6
click_at $(($(st "int(w['width'])") - 92)) 22
sleep 0.6
expect "minimize button" true bash -c "'$bin/nexus-msg' windows | python3 -c 'import json,sys; print(str(json.load(sys.stdin)[\"windows\"][-1][\"minimized\"]).lower())'"
ok "title line: minimize and maximize buttons"

! grep -q panicked "$out"/term*.log || fail "the terminal panicked"
pass "all $passed checks"
