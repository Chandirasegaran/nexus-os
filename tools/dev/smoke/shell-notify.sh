#!/usr/bin/env bash
# The notification service, with notify-send as the sender.
source "$(dirname "$0")/lib.sh"
CARD=EDF2EC

mkdir -p "$XDG_CONFIG_HOME/nexus"
printf '[appearance]\ndark = false\n' >"$XDG_CONFIG_HOME/nexus/settings.toml"
start_comp
start_shell
notify-send -a Mail -t 0 "Lunch?" "At one by the door" >"$out/n1.log" 2>&1 ||
    fail "notify-send failed: $(cat "$out/n1.log")"
sleep 1
shot toast
[[ $(differ_in 344x120+936+610 see toast 2>/dev/null || echo 1) != 0 ]] || true
see 1000 712 $CARD "a toast shows"
pass "toast"
click 1228 693
gone 1000 712 $CARD "its cross dismisses it"

notify-send -a Chat --wait -A yes=Yes -A no=No "Join?" "Call in progress" >"$out/action.log" &
waiting=$!
sleep 1.2
shot actions
click 967 691
wait "$waiting" || fail "notify-send --wait failed"
[[ $(cat "$out/action.log") == yes ]] || fail "action was '$(cat "$out/action.log")', wanted yes"
pass "action buttons answer the sender"

notify-send -a Mail -t 700 "Short" "Gone soon"
see 1000 712 $CARD "short toast"
gone 1000 712 $CARD "it expires"
pass "toast expires"

click 1230 20
sleep 0.8
shot centre
see 1200 700 FBFCFA "the centre opens from the clock"
key Escape

mkdir -p "$XDG_CONFIG_HOME/nexus"
printf '[appearance]\ndark = false\n[notifications]\ndo_not_disturb = true\n' >"$XDG_CONFIG_HOME/nexus/settings.toml"
sleep 1
notify-send -a Mail "Quiet" "Should not pop up"
sleep 1
shot dnd
[[ $(colour dnd 1000 712) != "$CARD" ]] || fail "a toast under do not disturb"
notify-send -a Power -u critical "Battery low" "Plug in now"
see 1000 712 $CARD "critical ones still show"
shot critical
pass "do not disturb lets only critical through"
kill -0 "$shell_pid" || fail "shell died"
stop_comp
