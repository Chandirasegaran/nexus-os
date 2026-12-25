#!/usr/bin/env bash
# A screen that comes while the shell runs gets its own bars, and the other
# screen does not get a second pair.
source "$(dirname "$0")/lib.sh"

# The room each lit screen's bars take, top and bottom.
bars() {
    msg outputs | python3 -c 'import json,sys
out = []
for o in sorted(json.load(sys.stdin)["outputs"], key=lambda o: o["name"]):
    if not o.get("enabled", True): continue
    r, w = o["rect"], o["work_area"]
    out.append("%s:%d:%d" % (o["name"], w["y"] - r["y"], r["y"] + r["h"] - w["y"] - w["h"]))
print(" ".join(out))'
}
second() { # true or false
    msg '{"cmd":"configure-outputs","outputs":[{"name":"winit","enabled":true,"x":0,"y":0,"scale":1.0},{"name":"winit-2","enabled":'"$1"',"x":640,"y":0,"scale":1.0}]}' >/dev/null
}

start_comp two NEXUS_OUTPUTS=2
start_shell
sleep 1
read -r -a both <<<"$(bars)"
top=${both[0]#*:}
[[ ${both[1]#*:} == "$top" && $top != 0:0 ]] || fail "the screens differ at the start: ${both[*]}"
for round in $(seq 6); do
    second false
    expect "round $round, one screen" "winit:$top" bars
    # The new screen appears while the pointer is on the old one.
    move 200 300
    second true
    expect "round $round, a bar of each kind on each screen" "winit:$top winit-2:$top" bars
    sleep "0.$((round % 4))"
    [[ $(bars) == "winit:$top winit-2:$top" ]] || fail "round $round changed afterwards: $(bars)"
done
shot again
pass "six screens plugged in, one top bar and one task bar on each"
kill -0 "$shell_pid" || fail "the shell died"
! grep -q panicked "$out/shell.log" || fail "a panic was logged"
stop_comp
