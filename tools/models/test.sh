#!/usr/bin/env bash
# What tools/models/face.sh refuses. No network: a pretend curl stands in.
#   tools/models/test.sh [FOLDER with the two real files]
set -euo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
real="${1:-}"
t="$(mktemp -d)"
trap 'rm -rf "$t"' EXIT
a=face_detection_yunet_2023mar.onnx
b=face_recognition_sface_2021dec.onnx
pass() { echo "PASS  $1"; }
fail() { echo "FAIL  $1"; exit 1; }
run() { env NEXUS_FACE_MODELS="$1" PATH="$t/bin:$PATH" bash "$here/face.sh" "$t/out" >"$t/said" 2>&1; }
refuses() { # from words
  ! run "$1" || fail "accepted: $2"
  grep -q "$2" "$t/said" || fail "said $(cat "$t/said"), wanted $2"
  [ ! -e "$t/out" ] || fail "something was left after: $2"
}
# A pretend curl: hands out what is in $t/served under the last part of the address.
mkdir -p "$t/bin" "$t/served" "$t/from"
cat >"$t/bin/curl" <<CURL
#!/bin/sh
while [ \$# -gt 1 ]; do [ "\$1" = --output ] && out=\$2; shift; done
cp "$t/served/\${1##*/}" "\$out"
CURL
chmod +x "$t/bin/curl"

mkdir "$t/out" && echo old >"$t/out/stale"
run "" || fail "a build without models stopped"
grep -q "WITHOUT its models" "$t/said" || fail "did not say it has no models"
[ ! -e "$t/out" ] || fail "something was left in a build without models"
pass "without the setting: said, nothing staged, the build goes on"

refuses "$t/from" "has no $a"
pass "a missing file stops the build"
echo short >"$t/from/$a"
refuses "$t/from" "wrong size"
pass "a file cut short stops the build"
head -c 232589 /dev/zero >"$t/from/$a"
refuses "$t/from" "checksum differs"
pass "a changed file stops the build"
head -c 232589 /dev/zero >"$t/served/$a"
refuses fetch "checksum differs"
pass "a download that is not the published file stops the build"

if [ -n "$real" ]; then
  run "$real" || fail "the real files were refused: $(cat "$t/said")"
  [ "$(ls "$t/out" | wc -l)" = 4 ] || fail "not two models and two licences"
  pass "the published files are taken from a folder, with their licences"
  cp "$real/$a" "$real/$b" "$t/served/"
  run fetch || fail "fetching the published files: $(cat "$t/said")"
  [ "$(ls "$t/out" | wc -l)" = 4 ] || fail "not two models and two licences"
  pass "and by fetching them"
fi
