#!/usr/bin/env bash
# End-to-end checks of nexus-comp and nexus-shell on virtual X servers.
# Run inside the build container:  tools/dev/run.sh tools/dev/smoke.sh [name...]
# Screenshots and logs land in .scratch/smoke/<scenario>/ (git-ignored).
set -euo pipefail
cd "$(dirname "$0")/../.."
[[ -f /.dockerenv ]] || { echo "run this inside the container (tools/dev/run.sh)"; exit 2; }

echo "== build (release)"
cargo build -q --release -p nexus-shell -p nexus-comp -p nexus-ipc -p nexus-portal -p nexus-calc -p nexus-files -p nexus-settings -p nexus-lock -p nexus-greeter -p nexus-ask -p nexus-setup
cargo build -q --release -p nexus-portal --example inuse
# The location question is asked by the program watching: here the example.
cp "${CARGO_TARGET_DIR:-target}/release/nexus-portal-chooser" "${CARGO_TARGET_DIR:-target}/release/examples/"
cargo build -q --release -p nexus-comp --example chaos --example probe

scenarios=("$@")
if ((${#scenarios[@]} == 0)); then
    for f in tools/dev/smoke/*.sh; do
        [[ $f == */lib.sh || $f == */settings-looks.sh ]] || scenarios+=("$(basename "$f" .sh)")
    done
fi
mkdir -p .scratch/smoke
declare -A pids
SECONDS=0
# Eight at a time: with more, pictures come late, and the PC runs out of
# inotify instances (128 per user on many systems).
for s in "${scenarios[@]}"; do
    while (($(jobs -rp | wc -l) >= ${SMOKE_JOBS:-8})); do sleep 0.2; done
    timeout 150 bash "tools/dev/smoke/$s.sh" >".scratch/smoke/$s.out" 2>&1 &
    pids[$s]=$!
done
failed=0
for s in "${scenarios[@]}"; do
    status=0
    wait "${pids[$s]}" || status=$?
    cat ".scratch/smoke/$s.out"
    if ((status != 0)); then
        echo "FAILED: $s (exit $status)"
        failed=1
    fi
done
echo "== ${#scenarios[@]} scenarios in ${SECONDS}s"
((failed == 0)) && echo "ALL SMOKE TESTS PASSED"
exit "$failed"
