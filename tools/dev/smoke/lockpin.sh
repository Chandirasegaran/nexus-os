#!/usr/bin/env bash
# The lock screen with a PIN: one box takes the PIN or the password.
# accounts
source "$(dirname "$0")/lib.sh"
source "$(dirname "$0")/lockpin.bash"

start_comp "" NEXUS_LOCKER="$bin/nexus-lock" NEXUS_XWAYLAND=0
for theme in light dark; do
    printf '[appearance]\ndark = %s\n' "$([[ $theme == dark ]] && echo true || echo false)" >"$conf"
    lock
    shot "lock-$theme-pin"
    switch
    shot "lock-$theme-password"
    (($(differ "lock-$theme-pin" "lock-$theme-password") > 200)) || fail "the button changes nothing"
    unlocks "$pw" "the password"
done
pass "both ways, light and dark"

lock
switch
for _ in 1 2 3 4 5 6; do stays $pin "the PIN typed as the password"; sleep 2; done
sleep 12
switch
unlocks $pin "the PIN, after six times typed as the password"
pass "a PIN typed as the password is refused and costs no try"

lock
stays "$pw" "the password typed as a PIN"
sleep 4 # its first four characters went by themselves
for _ in 1 2 3 4; do keys 1111; sleep 4; done # past the growing wait
sleep 12
shot lock-off
[[ $(ask status root) == "off 1" ]] || fail "five wrong tries: $(ask status root)"
unlocks "$pw" "the password, by itself in the box after five wrong"
pass "the password is not taken as a PIN; five wrong turn to the password"

new_pin
kill "$authd"; wait "$authd" 2>/dev/null || true
lock
shot lock-no-service
unlocks "$pw" "the password without the service"
pass "without the service the password works"
! grep -qF "$pw" "$log" "$out/authd.log" || fail "the password is in a log"
stop_comp
daemon
