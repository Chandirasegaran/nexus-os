#!/usr/bin/env bash
# A program that is already open comes before the others when it is given
# something to open: ours, and one that only knows the standard way.
source "$(dirname "$0")/lib.sh"

export XDG_DATA_HOME="$HOME/data" XDG_STATE_HOME="$HOME/state"
echo one >"$out/one.txt"
echo two >"$out/two.txt"
start_comp "" NEXUS_XWAYLAND=0
export WAYLAND_DISPLAY="$sock"
front() { msg windows | python3 -c 'import json,sys; print(next((w["app_id"] for w in json.load(sys.stdin)["windows"] if w["focused"]), ""))'; }

"$bin/nexus-edit" "$out/one.txt" >"$out/edit.log" 2>&1 &
expect "the editor is open" org.nexusos.TextEditor front
foot >"$out/foot.log" 2>&1 &
expect "another window is before it" foot front
"$bin/nexus-edit" "$out/two.txt" >>"$out/edit.log" 2>&1
expect "the editor comes forward with the second file" org.nexusos.TextEditor front
expect "in the same window" 2 stat_of windows
shot editor
pass "an open editor comes forward with the file it is given"

if command -v firefox-esr >/dev/null; then
    mkdir -p "$HOME/ff"
    echo 'user_pref("browser.shell.checkDefaultBrowser", false);user_pref("browser.aboutwelcome.enabled", false);user_pref("datareporting.policy.dataSubmissionEnabled", false);user_pref("browser.tabs.warnOnClose", false);' >"$HOME/ff/user.js"
    export MOZ_ENABLE_WAYLAND=1
    ff() { env "$@" >>"$out/firefox.log" 2>&1; }
    ff firefox-esr --profile "$HOME/ff" about:blank &
    for _ in $(seq 300); do [[ $(front) == firefox* ]] && break; sleep 0.1; done
    sleep 3
    foot >"$out/foot2.log" 2>&1 &
    expect "a window is before Firefox" foot front
    ff firefox-esr --profile "$HOME/ff" "file://$out/one.txt" || true
    sleep 1.5
    [[ $(front) == foot ]] || fail "a program came forward without leave"
    token=$(python3 - <<'PY'
import json, os, socket
s = socket.socket(socket.AF_UNIX)
s.connect(os.environ["NEXUS_SOCKET"])
s.sendall(b'{"cmd":"pass"}\n')
answer = s.makefile().readline()
print(json.loads(answer).get("token") or answer)
PY
)
    ff XDG_ACTIVATION_TOKEN="$token" firefox-esr --profile "$HOME/ff" "file://$out/two.txt" || true
    for _ in $(seq 50); do [[ $(front) == firefox* ]] && break; sleep 0.1; done
    [[ $(front) == firefox* ]] || fail "Firefox stayed behind: $(front)"
    pass "Firefox comes forward with leave, and not without"
fi
stop_comp
