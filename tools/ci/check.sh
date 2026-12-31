#!/usr/bin/env bash
# One half of the whole check, inside the test container.
#   check.sh code      clippy and the unit tests
#   check.sh desktop   every smoke test
set -uo pipefail
mkdir -p /usr/share/fonts/truetype/nexus .scratch
cp -r assets/fonts/* /usr/share/fonts/truetype/nexus/ && fc-cache -f
# A file .ci-quick holds the crates on its first line and the smoke tests on its
# second: then only those are checked (see the skill nexusos-dev).
crates=() tests=()
if [[ -f .ci-quick ]]; then
    { read -ra crates; read -ra tests; } <.ci-quick
    export SMOKE_CRATES="${crates[*]}"
    echo "== quick: ${crates[*]} / ${tests[*]}"
fi
what=(--workspace)
((${#crates[@]} == 0)) || what=("${crates[@]/#/-p}")
case ${1:-} in
    code)
        cargo clippy -q --release "${what[@]}" --all-targets --locked -- -D warnings || exit 1
        echo "clippy ok"
        python3 -B tools/ci/packages_check_test.py || exit 1
        cargo test --release "${what[@]}" --locked >.scratch/unit.log 2>&1
        r=$?
        ((r == 0)) || grep -E "^error|panicked|FAILED|failures:" -A6 .scratch/unit.log | tail -60
        awk '/^test result/ {p += $4; f += $6} END {print p, "passed", f, "failed"}' .scratch/unit.log
        exit $r
        ;;
    desktop)
        if ((${#crates[@]} && ${#tests[@]} == 0)); then exit 0; fi
        bash tools/dev/smoke.sh "${tests[@]}" >.scratch/smoke.log 2>&1
        r=$?
        # A test that failed among the others gets one run by itself: slow
        # machines make pictures late.
        failed=$(sed -n 's/^FAILED: \([a-z0-9-]*\).*/\1/p' .scratch/smoke.log)
        grep -E "^FAIL|^SKIP|scenarios|^ALL" .scratch/smoke.log | cut -c1-200
        if ((r != 0)) && [[ -n $failed ]]; then
            r=0
            for s in $failed; do
                echo "== again, alone: $s"
                bash tools/dev/smoke.sh "$s" >.scratch/again.log 2>&1 || r=1
                grep -E "^FAIL|^ALL" .scratch/again.log | cut -c1-200
            done
        elif ((r != 0)); then
            tail -30 .scratch/smoke.log
        fi
        exit $r
        ;;
    *) sed -n 2,5p "$0"; exit 2 ;;
esac
