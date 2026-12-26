#!/usr/bin/env bash
# Put face unlock's two models and their licences into OUT, for the package:
#   tools/models/face.sh OUT
#   NEXUS_FACE_MODELS=/folder   take them from that folder
#   NEXUS_FACE_MODELS=fetch     download them from the addresses below
#   not set                     build without them: face unlock is not shown
# A file with another size or checksum stops the build. The same numbers are in
# crates/nexus-faced/src/model.rs, which checks them again on the computer.
set -euo pipefail
out="${1:?where to}"
here="$(cd "$(dirname "$0")" && pwd)"
from="${NEXUS_FACE_MODELS:-}"
zoo=https://github.com/opencv/opencv_zoo/raw/refs/heads/main/models
# name  size  sha256  folder  licence
models='face_detection_yunet_2023mar.onnx 232589 8f2383e4dd3cfbb4553ea8718107fc0423210dc964f9f4280604804ed2552fa4 face_detection_yunet LICENSE.face_detection_yunet
face_recognition_sface_2021dec.onnx 38696353 0ba9fbfa01b5270c96627c4ef784da859931e02f04419c829e83484087c34e79 face_recognition_sface LICENSE.face_recognition_sface'

rm -rf "$out"
if [ -z "$from" ]; then
  echo "face unlock: built WITHOUT its models, so it is not shown (NEXUS_FACE_MODELS is not set)"
  exit 0
fi
work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT
while read -r name size sum folder licence; do
  if [ "$from" = fetch ]; then
    curl --proto '=https' --fail --silent --show-error --location --max-filesize "$size" \
      --output "$work/$name" "$zoo/$folder/$name"
  else
    cp "$from/$name" "$work/$name" || { echo "face unlock: $from has no $name" >&2; exit 1; }
  fi
  [ "$(stat -c %s "$work/$name")" = "$size" ] ||
    { echo "face unlock: $name has the wrong size" >&2; exit 1; }
  echo "$sum  $work/$name" | sha256sum --check --status ||
    { echo "face unlock: $name is not the published file (its checksum differs)" >&2; exit 1; }
  cp "$here/$licence" "$work/$licence"
done <<<"$models"
mkdir -p "$(dirname "$out")"
mkdir "$out"
cp "$work"/* "$out/"
chmod 755 "$out"
chmod 644 "$out"/*
echo "face unlock: built with its models"
