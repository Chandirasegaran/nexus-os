#!/usr/bin/env bash
# Put our Firefox add-on, signed by Mozilla, into OUT, for the package:
#   tools/addon/firefox.sh OUT
#   NEXUS_FIREFOX_ADDON=/path/signed.xpi   the signed file
#   not set                                build without it: nothing of the
#                                          add-on is installed or shown
# A file that is not signed, or that holds other code than the sources, stops
# the build. Whether the signature is good, Firefox itself decides.
set -euo pipefail
out="${1:?where to}"
root="$(cd "$(dirname "$0")/../.." && pwd)"
from="${NEXUS_FIREFOX_ADDON:-}"

rm -rf "$out"
if [ -z "$from" ]; then
  echo "Firefox add-on: built WITHOUT it (NEXUS_FIREFOX_ADDON is not set)"
  exit 0
fi
python3 -I - "$root/apps/nexus-get/firefox" "$from" <<'PY'
import json, pathlib, sys, zipfile
source, signed = map(pathlib.Path, sys.argv[1:])
def stop(why):
    sys.exit(f"Firefox add-on: {signed} {why}")
try:
    pack = zipfile.ZipFile(signed)
except (OSError, zipfile.BadZipFile):
    stop("cannot be read as an add-on")
names = set(pack.namelist())
if not names & {"META-INF/mozilla.rsa", "META-INF/cose.sig"}:
    stop("is not signed by Mozilla")
ours = {f.name for f in source.iterdir()}
if {n for n in names if not n.startswith("META-INF/")} != ours:
    stop("does not hold the same files as apps/nexus-get/firefox")
for name in sorted(ours):
    there, here = pack.read(name), (source / name).read_bytes()
    if name == "manifest.json":
        there, here = json.loads(there), json.loads(here)
    if there != here:
        stop(f"was made from another {name}: have the sources signed again")
PY
mkdir -p "$out"
install -m 644 "$from" "$out/nexus-get@nexusos.org.xpi"
chmod 755 "$out"
echo "Firefox add-on: built with it"
