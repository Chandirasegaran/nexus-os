# nexus-appd as root against real dpkg and apt: a local repository of small
# packages made here; install, upgrade, undo, remove, broken files, a system
# part and an interrupted install. Only in a container.
# accounts
# shellcheck shell=bash
[[ -f /.dockerenv ]] || exit 2
set -euo pipefail
name=appd
root="$(cd "$(dirname "${BASH_SOURCE[0]}")/../../.." && pwd)"
appd="${CARGO_TARGET_DIR:-$root/target}/release/nexus-appd"
[[ $(id -u) == 0 ]] || { echo "SKIP [$name]: not root"; exit 0; }
if ! command -v dpkg-repack >/dev/null; then
    { apt-get update -qq && apt-get install -y -qq --no-install-recommends dpkg-repack; } >/dev/null 2>&1 ||
        { echo "SKIP [$name]: dpkg-repack is not in this image and there is no network"; exit 0; }
fi
work=$(mktemp -d)
chmod 755 "$work"
fail() { echo "FAIL [$name]: $*"; tail -n 15 "$work/log" 2>/dev/null || true; exit 1; }
pass() { echo "PASS [$name]: $*"; }
trap 'rm -f /etc/apt/sources.list.d/nexus-test.list; dpkg --purge nx-app nx-lib nx-extra nx-bad nx-solo nexus-nxtest nx-needs >/dev/null 2>&1 || true' EXIT

mkdir -p "$work/repo"
deb() { # name version [depends] [postinst]
    local d="$work/build/$1-$2"
    mkdir -p "$d/DEBIAN" "$d/usr/share/$1"
    echo "$2" >"$d/usr/share/$1/version"
    printf 'Package: %s\nVersion: %s\nArchitecture: all\nMaintainer: Test <test@invalid>\nDescription: test package\n' "$1" "$2" >"$d/DEBIAN/control"
    [[ -z ${3:-} ]] || echo "Depends: $3" >>"$d/DEBIAN/control"
    if [[ -n ${4:-} ]]; then
        printf '#!/bin/sh\n%s\n' "$4" >"$d/DEBIAN/postinst"
        chmod 755 "$d/DEBIAN/postinst"
    fi
    dpkg-deb --root-owner-group -b "$d" "$work/repo/$1_$2_all.deb" >/dev/null
}
index() {
    (cd "$work/repo" && for f in *.deb; do
        dpkg-deb -f "$f"
        printf 'Filename: ./%s\nSize: %s\nSHA256: %s\n\n' "$f" "$(stat -c %s "$f")" "$(sha256sum "$f" | cut -d' ' -f1)"
    done >Packages)
}
version() { dpkg-query -W -f='${db:Status-Status} ${Version}' "$1" 2>/dev/null || echo none; }
a() { "$appd" "$@" >"$work/log" 2>&1; }

deb nx-lib 1.0
deb nx-app 1.0 "nx-lib"
deb nexus-nxtest 1.0 "nx-lib"
index
echo "deb [trusted=yes] file:$work/repo ./" >/etc/apt/sources.list.d/nexus-test.list
a refresh || fail "refresh"

a run '{"Install":["nx-app"]}' || fail "install"
[[ $(version nx-app) == "installed 1.0" && $(version nx-lib) == "installed 1.0" ]] || fail "not installed"
# What leaves the service is a percent and a fixed stage, never apt's words.
grep -q '% install$' "$work/log" || fail "no progress"
! grep -Eq 'Unpacking|Setting up [a-z-]+ \(amd64\)|Retrieving' <(grep -E '^ *[0-9]+% ' "$work/log") || fail "apt's words came through"
pass "install brings what it needs"

deb nx-lib 2.0
deb nx-extra 1.0
deb nx-app 2.0 "nx-lib (>= 2.0), nx-extra"
index
a refresh || fail "refresh 2"
a run '{"Update":["nx-app"]}' || fail "update"
[[ $(version nx-app) == "installed 2.0" && $(version nx-extra) == "installed 1.0" ]] || fail "not updated"
[[ -f /boot/nexus-undo-available ]] || fail "no undo flag for the boot menu"
# No repository to fetch from, though apt's lists still name one.
mv "$work/repo" "$work/gone"
a undo || fail "undo"
mv "$work/gone" "$work/repo"
[[ $(version nx-app) == "installed 1.0" && $(version nx-lib) == "installed 1.0" && $(version nx-extra) != installed* ]] || fail "undo left $(version nx-app) $(version nx-lib) $(version nx-extra)"
[[ ! -e /boot/nexus-undo-available ]] || fail "the undo flag stayed"
pass "update, then undo without any repository"

a run '{"Install":["nexus-nxtest"]}' || fail "install the system part"
a run '{"Remove":{"names":["nx-lib"],"purge":false}}' && fail "removed what the system needs"
grep -q "nexus-nxtest" "$work/log" || fail "the refusal does not name the part"
[[ $(version nx-lib) == installed* ]] || fail "nx-lib went"
pass "a system part cannot be taken"

# apt reads a name it does not know as a pattern: "nx-ap." would be nx-app.
a run '{"Remove":{"names":["nx-ap."],"purge":false}}' && fail "a pattern was taken for a name"
a run '{"Install":["nx-ex.ra"]}' && fail "a pattern was installed"
[[ $(version nx-app) == installed* ]] || fail "a pattern removed nx-app"
a run '{"Remove":{"names":["nx-app"],"purge":false}}' || fail "remove"
[[ $(version nx-app) != installed* ]] || fail "still there"
a run '{"Install":["-oDebug=1"]}' && fail "an option was taken for a name"
pass "remove; patterns and options are not names"

head -c 200 "$work/repo/nx-extra_1.0_all.deb" >"$work/broken.deb"
a inspect "$work/broken.deb" && fail "a cut-off package was accepted"
grep -q broken "$work/log" || fail "broken: wrong words"
a inspect "$work/repo/nx-app_2.0_all.deb" || fail "inspect"
token=$(grep -o '"token":"[^"]*' "$work/log" | cut -d'"' -f4)
a run "{\"InstallDeb\":\"$token\"}" || fail "install the file"
[[ $(version nx-app) == "installed 2.0" ]] || fail "file not installed"
pass "a broken file refused, a good one installed from root's copy"

# A package whose script fails the first time, as after a power cut.
deb nx-bad 1.0 "" "[ -e $work/ok ] || exit 1"
index
a refresh || fail "refresh 3"
a run '{"Install":["nx-bad"]}' && fail "a failing script passed"
touch "$work/ok"
a repair || fail "repair"
[[ $(version nx-bad) == "installed 1.0" && -z $(dpkg --audit) ]] || fail "not repaired: $(version nx-bad)"
pass "an unfinished install is finished"

deb nx-solo 1.0
a inspect "$work/repo/nx-solo_1.0_all.deb" || fail "inspect nx-solo"
token=$(grep -o '"token":"[^"]*' "$work/log" | cut -d'"' -f4)
a run "{\"InstallDeb\":\"$token\"}" || fail "install nx-solo"
! grep -q '% download' "$work/log" || fail "a file with nothing to fetch said it downloads"
pass "nothing to fetch, nothing said to be downloading"
