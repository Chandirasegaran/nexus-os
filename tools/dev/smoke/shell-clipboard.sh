#!/usr/bin/env bash
# Clipboard history and emoji, pasted into a terminal.
source "$(dirname "$0")/lib.sh"

start_comp
start_shell
wl() { env WAYLAND_DISPLAY="$sock" "$@"; }
wl wl-copy "first copy"
sleep 0.5
wl wl-copy -t x-kde-passwordManagerHint secret
sleep 0.5
wl wl-copy "second copy"
sleep 0.5

open_foot 1 sh -c "cat >'$out/pasted'"
msg action clipboard-history >/dev/null
sleep 1
shot history
key Down
key Down
key Return # the older one
sleep 1
key Return
msg action emoji >/dev/null
sleep 1
shot emoji
text_in "grinning face"
key Return
sleep 1
key Return
msg action search >/dev/null
sleep 0.8
text_in "6*7"
key Return # copies the result
sleep 0.5
msg action clipboard-history >/dev/null
sleep 1
shot history-after
key Return
sleep 1
key Return
sleep 0.3
key ctrl+d
sleep 0.5
printf 'first copy\n\xf0\x9f\x98\x80\n42\n' >"$out/wanted"
cmp "$out/pasted" "$out/wanted" || fail "pasted: $(cat "$out/pasted")"
pass "history pastes, secrets are not offered, emoji are typed, sums are copied"
kill -0 "$shell_pid" || fail "shell died"
stop_comp
