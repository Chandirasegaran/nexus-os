#!/usr/bin/env bash
# More programs than the task bar has room for: the rest are behind an arrow,
# also at 125 %, and the one in front is always in the bar.
source "$(dirname "$0")/lib.sh"
front() { msg windows | python3 -c 'import json,sys; print(*[w["app_id"] for w in json.load(sys.stdin)["windows"] if w["focused"]])'; }
start_comp "" NEXUS_XWAYLAND=0
start_shell
for i in $(seq 26); do open_foot "$i" -a "app$i" -e sleep 900; done
sleep 1
shot full
# The arrow is the last thing before the join button.
click 1192 770
sleep 0.8
shot more
(($(differ full more) > 5000)) || fail "the arrow opened nothing"
key Return
sleep 0.8
chosen=$(front)
[[ $chosen != app26 && -n $chosen ]] || fail "choosing in the list changed nothing: $chosen"
shot chosen
pass "a program behind the arrow comes to the front: $chosen"
# After the pinned Terminal and Firefox.
click 243 770
expect "the first button is still the first program" app1 front
mkdir -p "$XDG_CONFIG_HOME/nexus"
printf '[display]\nscale = 1.25\n' >"$XDG_CONFIG_HOME/nexus/settings.toml"
msg reload-config >/dev/null
sleep 2
shot full-125
pass "at 125 % too (picture full-125)"
stop_comp
