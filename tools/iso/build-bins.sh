#!/usr/bin/env bash
# Build our programs for the ISO: tools/iso/build-bins.sh OUT
# An explicit list, so that nothing is forgotten and no old stub slips in.
set -euo pipefail
out="$(realpath -m "${1:?where to}")"
root="$(cd "$(dirname "$0")/../.." && pwd)"
programs=(
  admin-helper appd apps ask authd backup calc castd comp disks drivers edit faced files get greeter installer lock msg music
  archive calendar clock photos portal portal-chooser portal-files portal-print remind remote remoted restore session settings setup shell snip splash system-helper tasks terminal tray-watcher update weather weather-service
)
rm -rf "$out.new"
mkdir -p "$out.new"
# First, so that a wrong file stops the build before the hour of compiling.
"$root/tools/models/face.sh" "$out.new/face"
"$root/tools/addon/firefox.sh" "$out.new/firefox"
docker run --rm --init --cpus "${NEXUS_CPUS:-8}" --memory 6g \
  -v "$root:/src:ro" -v nexusos-registry:/opt/cargo/registry \
  -v "${NEXUS_TARGET_VOLUME:-nexusos-target}:/target" -v "$out.new:/out" \
  -e CARGO_TARGET_DIR=/target -w /src "${NEXUS_BUILD_IMAGE:-nexusos-unlock-test}" \
  bash -ec 'cargo build -q --locked --release --workspace --bins --lib
    for p; do install -s -m 755 "/target/release/nexus-$p" /out/; done
    install -s -m 644 /target/release/libpam_nexus_pin.so /target/release/libpam_nexus_face.so /target/release/libnexus_write_order.so /out/
    # The made-up camera and model of the tests never ship.
    ! grep -rqa NEXUS-FACE-STANDIN /out' _ "${programs[@]}"
rm -rf "$out"
mv "$out.new" "$out"
ls "$out" | wc -l
