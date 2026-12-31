#!/usr/bin/env bash
# Going back after a bad update, in virtual machines (see restore_test.py).
#   tools/iso/restore-test.sh ISO [plain|encrypted]...
# ISO is a released NexusOS. This checkout's programs and package are built
# first (Docker), then installed on top of the released system.
# Needs: KVM, docker, qemu-system-x86, qemu-utils, ovmf, python3; about 30 GB
# free. Disks are image files; nothing of this computer is changed.
# NEXUS_DEB      a package already built from this checkout: nothing is built
# NEXUS_VERSION  its version, higher than the ISO's (default 0.1.2.2)
# NEXUS_VM_DIR   where images, screens and logs go (default ../build/vm)
set -euo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
root="$(cd "$here/../.." && pwd)"
[[ $# -ge 1 && -f $1 ]] || { sed -n '2,11p' "$0"; exit 2; }
iso="$(realpath "$1")"; shift
[[ -w /dev/kvm ]] || { echo "restore-test: /dev/kvm cannot be used" >&2; exit 2; }
export NEXUS_VERSION="${NEXUS_VERSION:-0.1.2.2}"

if [[ -z ${NEXUS_DEB:-} ]]; then
  work="$(realpath -m "${NEXUS_VM_DIR:-$root/../build/vm}/restore-build")"
  image="${NEXUS_BUILD_IMAGE:-nexusos-unlock-test}"
  docker build -q -t nexusos-dev "$root/tools/dev"
  docker build -q -t "$image" -f "$root/tools/ci/test.Dockerfile" "$root/tools/ci"
  NEXUS_BUILD_IMAGE="$image" bash "$here/build-bins.sh" "$work/bins"
  # The build cache is large and not needed again here.
  [[ -z ${CI:-} ]] || docker volume rm "${NEXUS_TARGET_VOLUME:-nexusos-target}" >/dev/null
  rm -rf "${work:?}/deb"
  bash "$root/tools/deb/build.sh" --bins "$work/bins" --out "$work/deb"
  NEXUS_DEB="$work/deb/nexusos-$NEXUS_VERSION.deb"
fi
export NEXUS_DEB="$(realpath "$NEXUS_DEB")" NEXUS_ISO="$iso"
PYTHONDONTWRITEBYTECODE=1 exec python3 "$here/restore_test.py" "$@"
