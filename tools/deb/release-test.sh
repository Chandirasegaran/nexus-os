#!/usr/bin/env bash
# tools/release.sh with a thrown-away key and two folders in place of the server
# and GitHub: the good way, and everything it must refuse. Takes a few seconds,
# needs dpkg-deb and gpg, and sends nothing anywhere.
set -euo pipefail
root="$(cd "$(dirname "$0")/../.." && pwd)"
t="$(mktemp -d)"
trap 'gpgconf --homedir "$t/place/key/gnupg" --kill all 2>/dev/null || true; rm -rf "$t"' EXIT
place="$t/place" src="$t/src"
mkdir -p "$place/key/gnupg" "$place/server" "$place/github" "$src/tools/deb" "$src/tools/ci" "$src/docs/releases" "$t/out"
chmod 700 "$place/key/gnupg"
cp "$root/tools/release.sh" "$src/tools/"
cp "$root/tools/deb/repo.sh" "$src/tools/deb/"
# The ISOs here are made-up: a stand-in answers for the package check, which has
# tests of its own (tools/ci/packages_check_test.py).
printf 'import os, sys\nsys.exit(1 if os.path.exists(%s) else 0)\n' "'$t/unsafe'" >"$src/tools/ci/packages-check.py"
g=(gpg --homedir "$place/key/gnupg" --batch --quiet)
"${g[@]}" --passphrase '' --quick-gen-key 'Thrown away <a@invalid>' ed25519 sign never 2>/dev/null
"${g[@]}" --with-colons -K | awk -F: '/^fpr/ {print $10; exit}' >"$place/key/fingerprint"
"${g[@]}" --export >"$place/key/public.gpg"

make() { # version: notes, package and a small file as ISO
    printf '# NexusOS %s\nWords of %s.\n\n## New\n- A thing.\n' "$1" "$1" >"$src/docs/releases/$1.md"
    local d="$t/build-$1"
    mkdir -p "$d/DEBIAN" "$d/usr/share/nexusos"
    find "$src/docs/releases" -name '*.md' | sort -rV | xargs cat >"$d/usr/share/nexusos/news.md"
    printf 'Package: nexusos\nVersion: %s\nArchitecture: all\nMaintainer: t <t@invalid>\nDescription: t\n' "$1" >"$d/DEBIAN/control"
    dpkg-deb --root-owner-group -Znone -b "$d" "$t/out/nexusos-$1.deb" >/dev/null
    echo "iso $1" >"$t/out/nexusos-$1-amd64.iso"
}
release() { bash "$src/tools/release.sh" --try "$place" "$@" >"$t/log" 2>&1; }
ok() { release "$@" || { echo "FAIL: $*"; cat "$t/log"; exit 1; }; }
no() { # words it must say, then the command
    local words="$1" before after
    shift
    before="$(find "$place/server" "$place/github" -type f -exec sha256sum {} + 2>/dev/null | sort)"
    ! release "$@" || { echo "FAIL: not refused: $*"; exit 1; }
    grep -q -- "$words" "$t/log" || { echo "FAIL: $* did not say '$words'"; cat "$t/log"; exit 1; }
    after="$(find "$place/server" "$place/github" -type f -exec sha256sum {} + 2>/dev/null | sort)"
    [[ $before == "$after" ]] || { echo "FAIL: refused, but something changed: $*"; exit 1; }
}
offers() { # what both addresses must hold: version percent
    local a
    for a in server github; do
        [[ "$(sed -n 's/^Version: //p; s/^Phased-Update-Percentage: //p' "$place/$a/apt-index/Packages" | tr '\n' ' ')" == "$1" ]] ||
            { echo "FAIL: $a offers $(cat "$place/$a/apt-index/Packages"), wanted $1"; exit 1; }
        # The channel "Test": the same version, for everybody or for nobody.
        [[ "$(sed -n 's/^Version: //p; s/^Phased-Update-Percentage: //p' "$place/$a/apt-index-test/Packages" | tr '\n' ' ')" == "${1%% *}${1:+ }" ]] ||
            { echo "FAIL: $a: Test offers $(cat "$place/$a/apt-index-test/Packages"), wanted $1"; exit 1; }
        grep -qx "Suite: apt-index-test" "$place/$a/apt-index-test/Release"
        for i in apt-index apt-index-test; do
            gpgv --quiet --keyring "$place/key/public.gpg" "$place/$a/$i/InRelease" >/dev/null 2>&1 || { echo "FAIL: $a: signature of $i"; exit 1; }
        done
    done
}

only() { # what Test must hold, and what the others must hold, on both addresses
    local a
    for a in server github; do
        [[ "$(sed -n 's/^Version: //p' "$place/$a/apt-index-test/Packages")" == "$1" ]] || { echo "FAIL: $a: Test has not $1"; exit 1; }
        [[ "$(sed -n 's/^Version: //p' "$place/$a/apt-index/Packages" 2>/dev/null)" == "$2" ]] || { echo "FAIL: $a: the others have not '$2'"; exit 1; }
        gpgv --quiet --keyring "$place/key/public.gpg" "$place/$a/apt-index-test/InRelease" >/dev/null 2>&1 || { echo "FAIL: $a: signature of Test"; exit 1; }
    done
}

# A computer's own apt, with lists of its own: not one warning, on both
# addresses, and none either when it has the list of 0.1.1 ("Suite: stable") and
# gets the new one.
quiet() { # suite folder-of-lists
    command -v apt-get >/dev/null || { echo "SKIP: no apt-get here"; return 0; }
    local a="$t/apt" o
    mkdir -p "$a/lists/partial" "$a/cache/archives/partial" "$a/none"
    : >"$a/status"
    echo "deb [signed-by=$place/key/public.gpg] file:$2 $1/" >"$a/sources"
    # Nothing of this computer's own apt settings, hooks or lists.
    printf 'Dir::Etc::Main "%s";\nDir::Etc::Parts "%s";\n' /dev/null "$a/none" >"$a/conf"
    export APT_CONFIG="$a/conf"
    o=(-o "Dir::Etc::SourceList=$a/sources" -o Dir::Etc::SourceParts=- -o "Dir::State=$a" -o "Dir::State::Lists=$a/lists"
        -o Dir::Etc::Preferences=/dev/null -o "Dir::Etc::PreferencesParts=$a/none"
        -o "Dir::Cache=$a/cache" -o "Dir::State::status=$a/status" -o APT::Sandbox::User=root)
    if ! apt-get "${o[@]}" update >"$t/log" 2>&1 || grep -qE '^(W|E|N|Warning|Error|Notice):' "$t/log"; then
        echo "FAIL: apt on $1"
        cat "$t/log"
        exit 1
    fi
}
old_list() { # a list as 0.1.1 had it, an hour ago, signed
    local d="$t/old/apt-index"
    mkdir -p "$d"
    : >"$d/Packages"
    { printf 'Origin: NexusOS\nLabel: NexusOS\nSuite: stable\nDate: %s\nSHA256:\n' "$(LC_ALL=C date -u -d '-1 hour' '+%a, %d %b %Y %H:%M:%S UTC')"
        printf ' %s 0 Packages\n' "$(sha256sum "$d/Packages" | cut -d' ' -f1)"; } >"$d/Release"
    "${g[@]}" --yes --clearsign --output "$d/InRelease" "$d/Release"
}

# Before anything is out: a small version for the channel Test alone.
make 0.1.0.1
no "a test version is like" test 0.1.0 "$t/out"
no "is needed" test 0.1.0.2 "$t/out"
ok test 0.1.0.1 "$t/out"
only 0.1.0.1 ""
no "higher number" test 0.1.0.1 "$t/out"
make 0.1.0.2
ok test 0.1.0.2 "$t/out"
only 0.1.0.2 ""
echo "PASS: a test version reaches the channel Test and nobody else"
rm "$src/docs/releases"/0.1.0.*.md

make 0.1.1
no "nothing was published" promote 50
no "both needed" 0.1.2 "$t/out"
no "a version is like" 0.1 "$t/out"
cp "$src/docs/releases/0.1.1.md" "$t/notes"
echo "- One more." >>"$src/docs/releases/0.1.1.md"
no "changed after the package" 0.1.1 "$t/out"
cp "$t/notes" "$src/docs/releases/0.1.1.md"
mv "$place/key/public.gpg" "$t/public.gpg"
: >"$place/key/public.gpg"
no "would refuse this signature" 0.1.1 "$t/out"
mv "$t/public.gpg" "$place/key/public.gpg"
: >"$t/unsafe"
no "did not pass the security check" 0.1.1 "$t/out"
rm "$t/unsafe"
echo "PASS: refusals, with nothing sent"

ok 0.1.1 "$t/out"
offers "0.1.1 10 "
(cd "$place/github/v0.1.1" && sha256sum --quiet -c SHA256SUMS && gpgv --quiet --keyring "$place/key/public.gpg" SHA256SUMS.asc SHA256SUMS 2>/dev/null)
for a in server github; do cmp "$place/$a/apt-index/news.md" "$src/docs/releases/0.1.1.md"; done
file="$(sed -n 's/^Filename: //p' "$place/server/apt-index/Packages")"
cmp "$place/github/$file" "$t/out/nexusos-0.1.1.deb"
no "needs a higher number" 0.1.1 "$t/out"
echo "PASS: published: list, package and sums on both addresses"

for a in server github; do
    for i in apt-index apt-index-test; do
        rm -rf "$t/apt"
        quiet "$i" "$place/$a"
    done
done
# The same place, the old list first, then ours: what an installed computer sees.
rm -rf "$t/apt"
old_list
mkdir -p "$t/seen"
cp -R "$t/old/apt-index" "$t/seen/"
# The old one has the warning this change is about.
(quiet apt-index "$t/seen" >/dev/null) && { echo "FAIL: the old list should warn"; exit 1; }
cp "$place/server/apt-index"/* "$t/seen/apt-index/"
quiet apt-index "$t/seen"
echo "PASS: apt says nothing about the lists, also on a computer that had the old one"

ok promote 50
offers "0.1.1 50 "
ok promote 100
offers "0.1.1 "
no "how many percent" promote 0
no "how many percent" promote 101
ok stop
offers ""
ok refresh
offers ""
ok promote 100
offers "0.1.1 "
echo "PASS: 50 %, all, stopped, signed again, and back"

# Test goes ahead; the others keep theirs, whatever is done with it.
make 0.1.1.1
ok test 0.1.1.1 "$t/out"
only 0.1.1.1 0.1.1
ok promote 50
only 0.1.1.1 0.1.1
ok refresh
only 0.1.1.1 0.1.1
ok promote 100
echo "PASS: Test ahead of the others"

# What was tried on "Test" goes to everybody, the very same files.
# Its notes may be corrected, and the older versions' stay below them.
echo "- One more." >>"$src/docs/releases/0.1.1.1.md"
ok 0.1.1.1 "$t/out"
offers "0.1.1.1 10 "
grep -q "One more" "$place/server/apt-index/news.md"
[[ $(grep -c '^# NexusOS 0.1.1.1$' "$place/server/apt-index/news.md") == 1 ]]
grep -qx '# NexusOS 0.1.1' "$place/server/apt-index/news.md"

make 0.1.2
ok 0.1.2 "$t/out"
offers "0.1.2 10 "
[[ $(ls "$place/server/lists" | wc -l) -le 3 && -L $place/server/apt-index ]]
echo x >>"$place/server/apt-index/InRelease"
no "another list" promote 50
no "another list" refresh
echo "PASS: next version; a list that somebody changed is not built upon"
