#!/usr/bin/env bash
# Face unlock offered at the first sign-in, and the lock screen saying why it
# did not see. The camera and the model are made up.
# accounts
source "$(dirname "$0")/lib.sh"
source "$(dirname "$0")/face.bash"

conf="$XDG_CONFIG_HOME/nexus/settings.toml"
mkdir -p "$(dirname "$conf")"
printf '[appearance]\ndark = true\n' >"$conf"
offered="$HOME/.local/share/nexus/face-offered"
rm -f "$offered" "$out/settings-args"
mkdir -p "$XDG_RUNTIME_DIR/bin"
printf '#!/bin/sh\necho "$@" >>"%s/settings-args"\n' "$out" >"$XDG_RUNTIME_DIR/bin/nexus-settings"
chmod +x "$XDG_RUNTIME_DIR/bin/nexus-settings"

# The compositor runs what the shell asks for, so it needs the stand-in too.
start_comp offer NEXUS_XWAYLAND=0 PATH="$XDG_RUNTIME_DIR/bin:$PATH"
start_shell
expect "the offer" yes sh -c "test -e '$offered' && echo yes"
sleep 1
shot dark-offer
# "Set up" opens Sign-in options.
click 975 697
expect "Settings opened there" "--page signin" cat "$out/settings-args"
kill "$shell_pid" 2>/dev/null || true
stop_comp
start_comp offer-again NEXUS_XWAYLAND=0
start_shell
sleep 1
shot dark-offer-again
(($(differ dark-offer dark-offer-again) > 2000)) || fail "offered a second time"
kill "$shell_pid" 2>/dev/null || true
stop_comp
pass "face unlock is offered at the first sign-in, and only then"

lock() { msg action lock >/dev/null; expect "lock" true stat_of locked; sleep 2; }
[[ $(used root) == ok ]] || fail "the password was not recorded"
scene asha
learn root asha || fail "learning"
start_comp why NEXUS_LOCKER="$bin/nexus-lock" NEXUS_XWAYLAND=0
for why in dark far; do
    lock
    scene "asha $why"
    key Shift_L
    key BackSpace
    sleep 1
    for _ in $(seq 40); do grep -q . "$face/camera" 2>/dev/null || break; sleep 0.2; done
    sleep 2
    shot "lock-$why"
    expect "$why keeps it locked" true stat_of locked
    xdotool type --delay 40 "$pw"
    key Return
    expect "the password opens" false stat_of locked
done
(($(differ lock-dark lock-far) > 100)) || fail "too dark and too far read alike"
stop_comp
! grep -q panicked "$out"/*.log || fail "a panic was logged"
pass "the lock screen says too dark and come closer"
