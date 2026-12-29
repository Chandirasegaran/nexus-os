#!/usr/bin/env bash
# End-to-end checks of nexus-comp and nexus-shell on virtual X servers.
# Run inside the build container:  tools/dev/run.sh tools/dev/smoke.sh [name...]
# Screenshots and logs land in .scratch/smoke/<scenario>/ (git-ignored).
set -euo pipefail
cd "$(dirname "$0")/../.."
[[ -f /.dockerenv ]] || { echo "run this inside the container (tools/dev/run.sh)"; exit 2; }

echo "== build (release)"
if [[ -n ${SMOKE_CRATES:-} ]]; then
    # Only the desktop and the named programs, for a quick check of one app.
    read -ra names <<<"$SMOKE_CRATES"
    cargo build -q --release -p nexus-shell -p nexus-comp -p nexus-ipc -p nexus-portal "${names[@]/#/-p}"
else
cargo build -q --release -p nexus-shell -p nexus-comp -p nexus-ipc -p nexus-portal -p nexus-print -p nexus-calc -p nexus-snip -p nexus-files -p nexus-edit -p nexus-tasks -p nexus-admin -p nexus-lock -p nexus-greeter -p nexus-ask -p nexus-settings -p nexus-authd -p nexus-pam-pin -p nexus-setup -p nexus-photos -p nexus-forecast -p nexus-weather -p nexus-apps -p nexus-appd -p nexus-update -p nexus-disks -p nexus-music -p nexus-agenda -p nexus-calendar -p nexus-clock -p nexus-archive -p nexus-castd -p nexus-remote -p nexus-get -p nexus-terminal -p nexus-tray -p nexus-session -p nexus-system -p nexus-remoted -p nexus-backup -p nexus-faced -p nexus-pam-face -p face-standin
fi
cargo build -q --release -p nexus-portal --example inuse --example share
# Our remote desktop client, driven by the scenarios against nexus-remoted.
if [[ -z ${SMOKE_CRATES:-} || " $SMOKE_CRATES " == *" nexus-remote "* ]]; then
    drive=$(cargo test --release -p nexus-remote --no-run --message-format=json |
        python3 -c 'import json,sys
for line in sys.stdin:
    m = json.loads(line)
    if m.get("executable") and m["profile"]["test"]:
        print(m["executable"])')
    cp "$drive" "${CARGO_TARGET_DIR:-target}/release/nexus-remote-drive"
fi
# The location question is asked by the program watching: here the example.
cp "${CARGO_TARGET_DIR:-target}/release/nexus-portal-chooser" "${CARGO_TARGET_DIR:-target}/release/examples/"
cargo build -q --release -p nexus-comp --example chaos --example probe --example colour
cargo build -q --release -p nexus-castd --example pretend

scenarios=("$@")
if ((${#scenarios[@]} == 0)); then
    for f in tools/dev/smoke/*.sh; do
        [[ $f == */lib.sh || $f == */settings-looks.sh ]] || scenarios+=("$(basename "$f" .sh)")
    done
fi
mkdir -p .scratch/smoke
rm -f .scratch/smoke/*.status
declare -A pids
SECONDS=0
# Eight at a time: with more, pictures come late, and the PC runs out of
# inotify instances (128 per user on many systems).
run() { # scenario
    timeout "${SMOKE_LIMIT:-240}" bash "tools/dev/smoke/$1.sh" >".scratch/smoke/$1.out" 2>&1
}
# Those that change the accounts and passwords of the container share them, so
# they run one after another, beside the others.
alone=()
for s in "${scenarios[@]}"; do
    if grep -q '^# accounts$' "tools/dev/smoke/$s.sh"; then
        alone+=("$s")
        continue
    fi
    while (($(jobs -rp | wc -l) >= ${SMOKE_JOBS:-8})); do sleep 0.2; done
    run "$s" &
    pids[$s]=$!
done
if ((${#alone[@]})); then
    (
        for s in "${alone[@]}"; do
            run "$s" || echo $? >".scratch/smoke/$s.status"
        done
    ) &
    pids[alone]=$!
fi
failed=0
for s in "${scenarios[@]}"; do
    status=0
    if [[ -n ${pids[$s]:-} ]]; then
        wait "${pids[$s]}" || status=$?
    else
        wait "${pids[alone]}" 2>/dev/null || true
        [[ ! -e .scratch/smoke/$s.status ]] || status=$(cat ".scratch/smoke/$s.status")
    fi
    cat ".scratch/smoke/$s.out"
    if ((status != 0)); then
        echo "FAILED: $s (exit $status)"
        failed=1
    fi
done
echo "== ${#scenarios[@]} scenarios in ${SECONDS}s"
((failed == 0)) && echo "ALL SMOKE TESTS PASSED"
exit "$failed"
