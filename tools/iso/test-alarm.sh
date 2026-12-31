#!/usr/bin/env bash
# An alarm wakes a sleeping virtual machine: tools/iso/test-alarm.sh ISO OUT
# Builds this tree's two programs in the test container, puts them on an install
# of a released ISO and runs alarm_test.py. Needs docker, KVM, qemu and OVMF.
set -euo pipefail
iso="$(realpath "${1:?the released ISO}")"
out="$(realpath -m "${2:?where to}")"
root="$(cd "$(dirname "$0")/../.." && pwd)"
docker build -q -t nexusos-dev "$root/tools/dev"
docker build -q -t nexusos-ci -f "$root/tools/ci/test.Dockerfile" "$root/tools/ci"
mkdir -p "$out/bins"
docker run --rm --init --memory 6g \
  -v "$root:/src:ro" -v nexusos-registry:/opt/cargo/registry \
  -v "${NEXUS_TARGET_VOLUME:-nexusos-target}:/target" -v "$out/bins:/out" \
  -e CARGO_TARGET_DIR=/target -w /src nexusos-ci \
  bash -ec 'cargo build -q --locked --release -p nexus-agenda -p nexus-system
    install -s -m 755 /target/release/nexus-remind /target/release/nexus-system-helper /out/'
exec python3 -B "$root/tools/iso/alarm_test.py" "$iso" "$out" "$out/bins"
