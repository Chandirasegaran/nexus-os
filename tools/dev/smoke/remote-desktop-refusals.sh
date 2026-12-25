# Remote desktop refusals: older security, wrong passwords and the lock-out.
# accounts
# shellcheck shell=bash
. "$(dirname "${BASH_SOURCE[0]}")/lib.sh"
. "$root/tools/dev/rdp-remoted.sh"

start_remote_comp
start_shell
switch_on
free_display

if [[ -x $bin/nexus-settings ]]; then
    env WAYLAND_DISPLAY="$sock" "$bin/nexus-settings" --page remote >"$out/settings.log" 2>&1 &
    settings=$!
    wait_for "$log" 'window opened'
    sleep 3
    shot settings
    # The switch itself; polkit is the stand-in, not the password window.
    click 1075 215
    wait_port closed
    [[ ! -e /var/lib/nexus/remote/0.on ]] || fail "the switch did not turn it off"
    sleep 2
    shot settings-off
    # Off, the page has one group and no heading: the switch sits higher.
    click 1075 183
    wait_port open
    [[ -e /var/lib/nexus/remote/0.on ]] || fail "the switch did not turn it on again"
    pass "the switch in Settings turns it off and on again"
    kill "$settings"
    wait "$settings" || true
fi

freerdp right /p:"$rdp_password" +auth-only || fail "the right password: $(tail -n 8 "$out/right.log")"
for way in rdp tls; do
    freerdp "old-$way" /p:"$rdp_password" /sec:$way +auth-only && fail "$way security got in"
done
grep -q HYBRID_REQUIRED "$out/old-tls.log" || fail "TLS without NLA was not refused while agreeing"
grep -q HYBRID_REQUIRED "$out/old-rdp.log" || fail "old RDP security was not refused while agreeing"
pass "only Network Level Authentication"

# Our client looks at the certificate before it signs in: that is no try.
drive_start look "$rdp_password"
wait_for "$out/look.log" '^ended Certificate'
grep -qF "$(fingerprint)" "$out/look.log" || fail "another certificate than Settings shows"
sleep 1
guard=$XDG_RUNTIME_DIR/nexus-remoted.guard
[[ ! -e $guard || $(cut -d" " -f1,2 "$guard") == "0 0" ]] || fail "looking at the certificate counted as a wrong password"
pass "the certificate is the one Settings shows, and looking is no try"

n=0 fails=0 until=0
for wait in 0 3 5 9 17; do
    sleep "$wait"
    n=$((n + 1))
    drive_start "wrong$n" "not-the-password-$n" "$(fingerprint)"
    wait_for "$out/wrong$n.log" '^ended'
    grep -q '^connected' "$out/wrong$n.log" && fail "wrong password $n got in"
    for _ in $(seq 50); do
        read -r fails until _ 2>/dev/null <"$guard" && ((fails == n % 5 && until > 0)) && break
        sleep 0.1
    done
    ((fails == n % 5)) || fail "try $n is counted as $fails"
    ((n != 1)) || { sleep 1; shot wrong; }
done
sleep 1
shot locked-out
((until - $(date +%s) > 800)) || fail "no lock-out of 15 minutes"
sleep 3
freerdp after /p:"$rdp_password" +auth-only && fail "let in during the lock-out"
pass "five wrong passwords lock out, the right one too"

pkill -KILL -P "$comp_pid" -f '^/usr/libexec/nexus-remoted'
sleep 1
wait_port open
freerdp again /p:"$rdp_password" +auth-only && fail "a new start forgot the lock-out"
pass "the lock-out outlives the program"
grep -qE "$rdp_password|not-the-password" "$out"/comp*.log "$out/helper.log" && fail "a password is in a log"
helper RemoteOff >/dev/null
wait_port closed
stop_comp
pass "done"
