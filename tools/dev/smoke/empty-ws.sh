#!/usr/bin/env bash
# A workspace left empty goes away; one with a window stays, and one is always
# there.
source "$(dirname "$0")/lib.sh"

active() { msg outputs | python3 -c 'import json,sys; o=json.load(sys.stdin)["outputs"][0]; print(o["active_workspace"], o["workspaces"])'; }

start_comp
open_foot 1
key super+ctrl+d
expect "a new workspace" "1 2" active
key super+ctrl+Left
expect "left empty, it goes" "0 1" active

key super+ctrl+d
open_foot 2
expect "a window on the second" 1 field 2 workspace
key super+ctrl+Left
sleep 0.8
expect "it has a window, it stays" "0 2" active
# Its window is closed while nobody looks: gone at the next change.
msg close 2 >/dev/null
sleep 0.5
key super+ctrl+d
expect "the closed one and nothing else remains" "1 2" active
key super+ctrl+Left
expect "and the new one goes again" "0 1" active

# Moving the only window away leaves the first workspace empty.
msg '{"cmd":"move-to-workspace","id":1,"index":1}' >/dev/null
expect "moved to a second workspace" "0 2" active
key super+ctrl+Right
expect "the empty first one is gone" "0 1" active
expect "the window is still there" false field 1 minimized

# Not while the overview is open: its places must not move under the pointer.
key super+ctrl+d
expect "new" "1 2" active
key super+Tab
expect "overview" true stat_of overview
msg '{"cmd":"switch-workspace","index":0}' >/dev/null
sleep 0.8
expect "kept while the overview is open" "0 2" active
key Escape
expect "gone after it" "0 1" active
pass "empty workspaces are removed when left"
stop_comp
