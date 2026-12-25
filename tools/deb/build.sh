#!/usr/bin/env bash
# Build nexusos-<version>.deb from built programs (tools/iso/build-bins.sh).
#   tools/deb/build.sh --bins DIR --out DIR2 [--version V]
# V is for a test version such as 0.1.1.1, which Cargo.toml cannot hold.
set -euo pipefail
root="$(cd "$(dirname "$0")/../.." && pwd)"
bins="" out="" version=""
while [[ $# -gt 0 ]]; do
  case "$1" in
    --bins) bins="$(cd "$2" && pwd)"; shift 2 ;;
    --out) mkdir -p "$2"; out="$(cd "$2" && pwd)"; shift 2 ;;
    --version) version="$2"; shift 2 ;;
    *) echo "usage: $0 --bins DIR --out DIR" >&2; exit 2 ;;
  esac
done
[[ -n $bins && -n $out ]] || { echo "usage: $0 --bins DIR --out DIR" >&2; exit 2; }
[[ -n $version ]] || version="$(sed -n '/^\[workspace.package\]/,/^\[/s/^version *= *"\(.*\)"/\1/p' "$root/Cargo.toml")"
docker build -q -t nexusos-iso-builder "$root/tools/iso" >/dev/null
docker run --rm --init --memory 2g \
  -v "$root:/src:ro" -v "$bins:/bins:ro" -v "$out:/out" \
  nexusos-iso-builder bash /src/tools/deb/make.sh /src /bins "$version" /out
echo "package: $out/nexusos-$version.deb"
