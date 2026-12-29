#!/usr/bin/env bash
# Our Firefox add-on as one unsigned file: tools/addon/pack.sh OUT.xpi
# This is what Mozilla is given to sign (docs/downloads.md). Release Firefox
# does not take it unsigned; the tests give it to Firefox ESR.
set -euo pipefail
out="$(realpath -m "${1:?where to}")"
root="$(cd "$(dirname "$0")/../.." && pwd)"
mkdir -p "$(dirname "$out")"
python3 -I - "$root/apps/nexus-get/firefox" "$out" <<'PY'
import pathlib, sys, zipfile
source, out = map(pathlib.Path, sys.argv[1:])
with zipfile.ZipFile(out, "w", zipfile.ZIP_DEFLATED) as pack:
    for file in sorted(source.iterdir()):
        # The same file from the same sources, whenever it is made.
        entry = zipfile.ZipInfo(file.name, (2020, 1, 1, 0, 0, 0))
        entry.compress_type = zipfile.ZIP_DEFLATED
        entry.external_attr = 0o100644 << 16
        pack.writestr(entry, file.read_bytes())
PY
