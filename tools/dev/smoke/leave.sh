#!/usr/bin/env bash
# Programs leave cleanly when their last window closes, however short they ran:
# nothing of theirs may still use the display. LEAVE_ROUNDS for a long hunt.
source "$(dirname "$0")/lib.sh"
from="${LEAVE_BIN:-$bin}"
cc -shared -fPIC -O1 -o "$out/leave.so" "$root/tools/dev/smoke/leave.c" -ldl || fail "the watcher does not build"
start_comp
ids() { msg windows | python3 -c 'import json,sys; print(*[w["id"] for w in json.load(sys.stdin)["windows"]])'; }
bad=0
for round in $(seq "${LEAVE_ROUNDS:-2}"); do
    for app in nexus-files nexus-photos nexus-archive; do
        client env LD_PRELOAD="$out/leave.so" "$from/$app" >>"$out/$app.log" 2>&1 &
        pid=$!
        for _ in $(seq 100); do [[ -n $(ids) ]] && break; sleep 0.1; done
        id=$(ids)
        [[ -n $id ]] || fail "$app opened no window"
        sleep "0.$((RANDOM % 6 + 1))"
        # The pointer over the window all the while: events come until the end.
        for i in $(seq 40); do move $((500 + i * 5)) $((300 + i * 3)); done >/dev/null 2>&1 &
        moving=$!
        sleep "0.0$((RANDOM % 9))"
        msg close "${id%% *}" >/dev/null
        code=0; wait "$pid" || code=$?
        wait "$moving" || true
        ((code < 128)) || { bad=$((bad + 1)); echo "round $round: $app ended with $code"; }
    done
done
for app in nexus-files nexus-photos nexus-archive; do
    grep -q '^display closed, nobody listens' "$out/$app.log" || { bad=$((bad + 1)); echo "$app: never seen closing the display"; }
done
((bad == 0)) || fail "$bad programs crashed while leaving"
pass "every program left cleanly"
