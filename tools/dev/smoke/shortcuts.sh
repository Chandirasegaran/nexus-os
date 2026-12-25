#!/usr/bin/env bash
# The page "Keyboard shortcuts": listed and searched, changed by pressing new
# keys, swapped, switched off, reset, a program of one's own; and the recorder
# that borrows the keys gives them back: at once when Settings loses the
# keyboard, at a password window, on a locked screen, and after ten seconds.
source "$(dirname "$0")/lib.sh"
source "$(dirname "$0")/settings.bash"
printf '[appearance]\ndark = true\n' >"$conf"
mkdir -p "$XDG_DATA_HOME/applications"
printf '[Desktop Entry]\nType=Application\nName=AAA Mark\nExec=/usr/bin/touch %s\n' \
    "$XDG_RUNTIME_DIR/launched" >"$XDG_DATA_HOME/applications/mark.desktop"
# The password window waits for this file, so that it opens when the test says.
printf '#!/bin/sh\nwhile [ ! -e %q ]; do sleep 0.1; done\nrm %q\nexec env NEXUS_ASK_DEMO=1 %q\n' \
    "$XDG_RUNTIME_DIR/ask-now" "$XDG_RUNTIME_DIR/ask-now" "$bin/nexus-ask" >"$out/ask.sh"
chmod +x "$out/ask.sh"

start_comp a NEXUS_ASK="$out/ask.sh" NEXUS_LOCKER=/bin/false
start_shell
start

# What lies over the window: a menu or nothing.
over() { dbg state | python3 -c 'import json,sys; print(json.load(sys.stdin)["windows"][-1]["overlay"])'; }
bound() { # keys: what the settings file binds them to, or nothing.
    python3 -c 'import sys,tomllib
print(tomllib.load(open(sys.argv[1],"rb")).get("bindings",{}).get(sys.argv[2],""))' "$conf" "$1"
}
binds() { expect "$1" "$3" bound "$2"; }
waits=0
# The recorder is waiting.
waiting() {
    waits=$((waits + 1))
    wait_for "$log" 'recording keys$' "$waits"
    is "the sheet" record 'a["sheet"]["kind"]'
}
closed() { is "$1" "" 'a["sheet"]'; }
# choose ROW N: open the row's menu and take its Nth line, from 0.
choose() {
    go shortcuts "$1"
    key Return
    expect "a menu" menu over
    local i
    for ((i = 0; i <= $2; i++)); do key Down; done
    key Return
}
# request JSON: one request from a program that is not Settings.
request() {
    python3 -c 'import os,socket,sys
s=socket.socket(socket.AF_UNIX); s.connect(os.environ["NEXUS_SOCKET"]); s.sendall((sys.argv[1]+"\n").encode())
print(s.makefile().readline().strip())' "$1"
}

go shortcuts shortcut-search
is "every shortcut" true 'len(a["rows"]) > 55'
value "keys of lock" "Win + L" key:lock
shot list-dark
key Return
xdotool type --delay 20 "lock the"
is "searched by words" "['key:lock']" '[x for x in r if x.startswith("key:")]'
key ctrl+a BackSpace
key Tab
pass "listed and searched"

# Change by pressing new keys; it applies at once.
choose key:overview 0
waiting
shot recording
key super+g
closed "taken"
binds "new keys" super+g overview
binds "old keys" super+Tab none
value "keys of overview" "Win + G" key:overview
key super+g
expect "works at once" true stat_of overview
key super+g
expect "and closes" false stat_of overview
pass "changed, and the window manager has it at once"

# Keys another action has: asked first, then swapped.
choose key:files 0
waiting
key super+i
is "warns" "Win + I is taken" 'a["sheet"]["title"]'
shot taken
key Return
closed "swapped"
value "keys of files" "Win + I" key:files
value "keys of settings" "Win + E" key:settings
# Cancelled: nothing changes.
choose key:files 0
waiting
key super+e
is "warns again" form 'a["sheet"]["kind"]'
key Escape
closed "cancelled"
value "keys of files" "Win + I" key:files
pass "taken keys: swap or cancel"

choose key:files 0
waiting
key Escape
closed "Esc gives up"
value "keys of files" "Win + I" key:files
choose key:files 0
waiting
key a
closed "a letter alone"
value "keys of files" "Win + I" key:files
# The secure menu works even while recording, and ends it.
choose key:files 0
waiting
key ctrl+alt+Delete
closed "the secure menu keys"
sleep 1
key Escape
value "keys of files" "Win + I" key:files
value "keys of secure-menu" "Ctrl + Alt + Delete" key:secure-menu
pass "Esc, unusable keys and kept keys change nothing"

choose key:show-desktop 2
value "keys of show-desktop" Off key:show-desktop
binds "switched off" super+d none
choose key:show-desktop 1
value "keys of show-desktop" "Win + D" key:show-desktop
binds "back" super+d ""
pass "switched off and reset"

# A shortcut of one's own starts a program.
go shortcuts keys-new
key Return
expect "the programs" menu over
key Down Return
waiting
key super+o
closed "program keys"
binds "program" super+o app:mark
key super+o
expect "the program started" yes sh -c "[ -e '$XDG_RUNTIME_DIR/launched' ] && echo yes"
go shortcuts keys-find
key Return
waiting
key super+o
is "found by pressing" "['key:app:mark']" '[x for x in r if x.startswith("key:")]'
shot found
pass "own program shortcut, and search by pressing keys"

go shortcuts keys-reset
key Return
is "asks first" form 'a["sheet"]["kind"]'
key Return
closed "reset"
expect "nothing of one's own is left" no sh -c "grep -q bindings '$conf' && echo yes || echo no"
pass "reset all"

# Only the Settings window in front gets the keys.
[[ $(request '{"cmd":"capture-keys","on":true}') == *"only the Settings window"* ]] ||
    fail "another program may record"
pass "another program is refused"

# Losing the keyboard ends it at once.
go shortcuts key:files
choose key:files 0
waiting
started=$(date +%s%N)
open_foot 1
wait_for "$log" 'recording keys ended' "$waits"
(($(date +%s%N) - started < 5000000000)) || fail "focus loss took too long"
key super+Tab
expect "keys act again" true stat_of overview
key super+Tab
expect "closed again" false stat_of overview
msg close "$(msg windows | python3 -c 'import json,sys; print(next(w["id"] for w in json.load(sys.stdin)["windows"] if w["app_id"].startswith("foot")))')" >/dev/null
sleep 0.5
closed "no sheet after focus loss"
pass "focus lost: ends at once"

# Ten seconds, no longer.
choose key:files 0
waiting
started=$(date +%s)
for _ in $(seq 140); do grep -q 'recording keys timed out' "$log" && break; sleep 0.1; done
took=$(($(date +%s) - started))
grep -q 'recording keys timed out' "$log" || fail "no time limit"
((took >= 8 && took <= 12)) || fail "waited $took s"
closed "timed out"
pass "ten seconds at most"

# A password window: ends at once, and none can start while it is up.
choose key:files 0
waiting
touch "$XDG_RUNTIME_DIR/ask-now"
wait_for "$log" 'secure prompt open'
wait_for "$log" 'recording keys ended' "$waits"
[[ $(request '{"cmd":"capture-keys","on":true}') == *"locked"* ]] || fail "records beside a password window"
key Escape
wait_for "$log" 'secure prompt closed'
value "keys of files" "Win + E" key:files
pass "password window: ends it and refuses it"

# A locked screen: the same. Last, since nothing here unlocks it.
sleep 0.5
choose key:files 0
waiting
msg action lock >/dev/null
wait_for "$log" 'recording keys ended' "$waits"
[[ $(request '{"cmd":"capture-keys","on":true}') == *"locked"* ]] || fail "records while locked"
pass "locked screen: ends it and refuses it"

! grep -q panicked "$out/settings.log" "$log" || fail "a panic was logged"
