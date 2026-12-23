#!/usr/bin/env bash
# Our apps are native Rust. Fails if a web view, Electron or a script engine for
# a user interface gets into our code or into the packages of the ISO.
set -euo pipefail
cd "$(dirname "$0")/../.."
bad=0
crates='wry|tauri|tauri-[a-z-]+|webview2?(-[a-z-]+)?|web-view|webkit2gtk(-sys)?|webkit6|javascriptcore[a-z0-9-]*|servo|cef|cef-sys|dioxus-desktop|deno_core|v8|rusty_v8|boa_engine|rquickjs'
if grep -nE "^name = \"($crates)\"$" Cargo.lock; then echo "web engine among our crates"; bad=1; fi
packages='libwebkit[a-z0-9.-]*|webkit2gtk[a-z0-9.-]*|electron[0-9]*|libqt[56]webengine[a-z0-9-]*|qt[56]-webengine[a-z0-9-]*|gir1\.2-webkit[a-z0-9.-]*|libcef[a-z0-9-]*'
# With an argument, also the full package list of a built image.
for list in distro/packages.list "$@"; do
  if sed 's/#.*//' "$list" | grep -nE "(^|[[:space:]])($packages)([[:space:]:]|$)"; then echo "web engine in $list"; bad=1; fi
done
[ $bad = 0 ] && echo "native: ok"
exit $bad
