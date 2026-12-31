#!/usr/bin/env bash
# Publish NexusOS, or change who gets the version that is out. See docs/upgrades.md.
#
#   release.sh VERSION DIR   publish the tested nexusos-VERSION.deb and
#                            nexusos-VERSION-amd64.iso of DIR; 10 % get it at first,
#                            and everybody who chose the channel "Test". A version
#                            that was on "Test" alone goes to everybody this way
#   release.sh test VERSION DIR
#                            publish DIR/nexusos-VERSION.deb, a version like
#                            0.1.1.1, to the channel "Test" alone; an ISO beside
#                            it goes to GitHub too, as a pre-release
#   release.sh promote N     give it to N % of the computers (50, then 100)
#   release.sh stop          nobody more gets it
#   release.sh refresh       sign the same list again; it expires after 30 days
#   release.sh status        what both addresses offer now
#
# --try PLACE   before all others: use the folder PLACE as server and GitHub, and
#               the key in PLACE/key. Nothing leaves this computer.
#
# It asks for the password of the release key. Everything is made and signed
# before anything is sent, and the list is switched over last.
set -euo pipefail

root="$(cd "$(dirname "$0")/.." && pwd)"
repo=Chandirasegaran/nexus-os
site=https://nexusos.chandirasegaran.dpdns.org/apt
hub=https://github.com/$repo/releases/download
server="${NEXUS_RELEASE_SERVER:-segar-vm}"
folder=/srv/nexusos-apt
home="${NEXUS_RELEASE_HOME:-$HOME/.local/share/nexusos-release}"
list=(Packages Packages.gz news.md Release.gpg Release InRelease) # the signed ones last

die() { echo "release: $*" >&2; exit 1; }
say() { echo "== $*"; }

try=""
if [[ ${1:-} == --try ]]; then
    try="$(realpath "${2:?a folder}")"
    home="$try/key"
    mkdir -p "$try/server" "$try/github"
    shift 2
fi
[[ $# -gt 0 ]] || { sed -n '2,21p' "$0"; exit 2; }

now="$home/published" # the lists that are out, with what was stopped
suites=(apt-index-test apt-index)
work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT

key() { cat "$home/fingerprint" 2>/dev/null || die "no release key in $home"; }

# Make and sign the list of both channels: sign PERCENT repo.sh-options...
# "Test" has the same version for everybody at once. PERCENT may be empty: as it is.
sign() {
    local percent="$1" suite phase=() from=() ring="$root/distro/keys/nexusos-archive-keyring.gpg"
    shift
    [[ ! -t 0 ]] || { GPG_TTY="$(tty)"; export GPG_TTY; }
    [[ -z $try ]] || ring="$home/public.gpg"
    for suite in "${suites[@]}"; do
        phase=() from=()
        if [[ -n $percent ]]; then
            phase=(--phase "$percent")
            [[ $suite == apt-index || $percent == 0 ]] || phase=(--phase 100)
        fi
        [[ $# -gt 0 && $1 != --version ]] || from=(--from "$now/$suite")
        local channel=stable
        [[ $suite == apt-index ]] || channel="test"
        bash "$root/tools/deb/repo.sh" --out "$work/new" --key "$(key)" --gnupg "$home/gnupg" \
            --channel "$channel" "${phase[@]}" "${from[@]}" "$@" || die "the list was not signed; nothing was sent"
        # As a computer checks it: with the public keys that ship, and no others.
        gpgv --quiet --keyring "$ring" "$work/new/index/$suite/InRelease" >/dev/null 2>"$work/gpgv" ||
            die "computers would refuse this signature: $(cat "$work/gpgv")"
    done
}

get() { # address name: print the file, or fail
    if [[ -n $try ]]; then
        cat "$1/$2"
    else
        curl -fsSL --retry 3 --max-time 900 "$1/$2"
    fi
}
if [[ -n $try ]]; then site="$try/server" hub="$try/github"; fi

same() { # address name file: whether the address gives exactly this file
    [[ $(get "$1" "$2" | sha256sum | cut -d' ' -f1) == $(sha256sum "$3" | cut -d' ' -f1) ]]
}

# The new lists take the old ones' place in one step on the server: each time has
# its own folder, and a link is moved. GitHub, the second address, comes after it.
send_list() {
    local stamp f suite
    stamp="$(date -u +%Y%m%d-%H%M%S-%3N)"
    for suite in "${suites[@]}"; do
        mkdir -p "$work/list/$suite"
        for f in "${list[@]}"; do # what was stopped stays here only
            [[ ! -f $work/new/index/$suite/$f ]] || cp "$work/new/index/$suite/$f" "$work/list/$suite/"
        done
    done
    local switch="set -e; cd \"\$1\"
        for s in ${suites[*]}; do ln -sfn \"lists/\$2/\$s\" .next; mv -T .next \"\$s\"; done
        ls -1d lists/* | sort | head -n -3 | xargs -r rm -r --"
    if [[ -n $try ]]; then
        mkdir -p "$site/lists"
        cp -R "$work/list" "$site/lists/$stamp"
        bash -c "$switch" _ "$site" "$stamp"
        cp -R "$work/list"/* "$hub/"
    else
        # shellcheck disable=SC2029 # filled in here on purpose
        # tar, because the server need not have rsync.
        tar -C "$work/list" --mode=u=rwX,go=rX --owner=0 --group=0 -cf - . |
            ssh "$server" "mkdir -p $folder/lists/$stamp && tar -C $folder/lists/$stamp --no-same-owner -xpf -"
        ssh "$server" bash -s -- "$folder" "$stamp" <<<"$switch"
    fi
    for suite in "${suites[@]}"; do
        same "$site" "$suite/InRelease" "$work/list/$suite/InRelease" || die "the server does not give the new $suite"
    done
    # Remembered as soon as it is out, whatever happens to the second address.
    rm -rf "$now.new"
    mkdir "$now.new"
    # The list of a channel that was left alone stays as it was.
    [[ ! -d $now ]] || cp -R "$now/." "$now.new/"
    for suite in "${suites[@]}"; do
        rm -rf "${now:?}.new/$suite"
        cp -R "$work/new/index/$suite" "$now.new/"
    done
    rm -rf "$now"
    mv "$now.new" "$now"
    for suite in "${suites[@]}"; do
        if [[ -z $try ]]; then
            gh release view "$suite" -R "$repo" >/dev/null 2>&1 ||
                gh release create "$suite" -R "$repo" --prerelease --title "Update list ($suite)" \
                    --notes "The signed list that installed computers read when the website cannot be reached. Nothing to download here." >/dev/null
            for f in "${list[@]}"; do
                [[ ! -f $work/list/$suite/$f ]] || gh release upload "$suite" -R "$repo" --clobber "$work/list/$suite/$f" >/dev/null
            done
        fi
        same "$hub" "$suite/InRelease" "$work/list/$suite/InRelease" ||
            die "the server has the new list, GitHub not yet: run 'release.sh refresh' in a few minutes"
    done
    say "both addresses have the new list"
}

version_out() { # list: the newest version in it, or the one that was stopped
    { cat "$now/$1/Packages" "$now/$1/Packages.stopped" 2>/dev/null || true; } | sed -n 's/^Version: //p' | sort -V | tail -1
}

# A list made from an old copy would take a newer release away again.
is_newest() { # list
    [[ -f $now/$1/InRelease ]] || die "nothing was published from this computer yet"
    same "$site" "$1/InRelease" "$now/$1/InRelease" ||
        die "the server has another list than this computer remembers in $now; look at both first"
}

# GitHub builds the ISO into a draft (.github/workflows/iso.yml). It may stay when
# it is, byte for byte, the ISO that was tested here, and nothing else is there.
only_our_iso() { # version iso
    # Asked for directly: `gh release view` of Debian and Ubuntu has no digest yet.
    [[ $(gh api "repos/$repo/releases" -q ".[] | select(.tag_name == \"v$1\") | .assets[] | \"\(.name) \(.digest)\"") == \
        "nexusos-$1-amd64.iso sha256:$(sha256sum "$2" | cut -d' ' -f1)" ]]
}

# Whether GitHub has our very package and our very ISO under this version.
only_ours() { # version deb iso
    local has
    has="$(gh api "repos/$repo/releases" -q ".[] | select(.tag_name == \"v$1\") | .assets[] | \"\(.name) \(.digest)\"")"
    grep -qxF "nexusos-$1.deb sha256:$(sha256sum "$2" | cut -d' ' -f1)" <<<"$has" &&
        grep -qxF "nexusos-$1-amd64.iso sha256:$(sha256sum "$3" | cut -d' ' -f1)" <<<"$has"
}

publish() {
    local v="$1" dir deb iso notes f there=false draft=false
    [[ $v =~ ^[0-9]+\.[0-9]+\.[0-9]+(\.[0-9]+)?$ ]] || die "a version is like 0.1.2 or 0.1.2.1"
    dir="$(realpath "${2:?the folder with the tested files}")"
    deb="$dir/nexusos-$v.deb" iso="$dir/nexusos-$v-amd64.iso"
    notes="$root/docs/releases/$v.md"

    say "looking at everything first"
    [[ -f $deb && -f $iso ]] || die "$deb and $iso are both needed"
    [[ $(dpkg-deb -f "$deb" Package) == nexusos && $(dpkg-deb -f "$deb" Version) == "$v" ]] ||
        die "$deb is not nexusos $v"
    (($(stat -c %s "$iso") < 2147483648)) || die "the ISO is over 2 GB, the limit of GitHub"
    [[ -f $notes ]] || die "write $notes first"
    [[ $(head -1 "$notes") == "# NexusOS $v" ]] || die "$notes must begin with '# NexusOS $v'"
    # The same words as in the package, so that a computer shows one text.
    dpkg-deb --fsys-tarfile "$deb" | tar -xO ./usr/share/nexusos/news.md >"$work/news.md"
    [[ $(head -1 "$work/news.md") == "# NexusOS $v" ]] || die "What's new in the package is not about $v"
    if ! cmp -s "$notes" <(head -c "$(stat -c %s "$notes")" "$work/news.md"); then
        # After a time on "Test" the words may be put right. The list and GitHub
        # give the new ones; the package keeps its own.
        [[ $(version_out apt-index-test) == "$v" ]] || die "$notes was changed after the package was built"
        { cat "$notes"; echo; awk '/^# NexusOS / {n++} n > 1' "$work/news.md"; } >"$work/words.md"
        mv "$work/words.md" "$work/news.md"
    fi
    # Every Debian package in that very ISO, against Debian's security list.
    python3 -I "$root/tools/ci/packages-check.py" --iso "$iso" ||
        die "the packages of the ISO did not pass the security check above; nothing was sent"
    if [[ -f $now/apt-index/Packages ]]; then
        is_newest apt-index
        local was
        was="$(version_out apt-index)"
        dpkg --compare-versions "$v" gt "$was" || die "$was is out already; a new one needs a higher number"
    elif [[ -z $try ]] && curl -fsS -o /dev/null --max-time 20 "$site/apt-index/InRelease" 2>/dev/null; then
        die "the server has a list, but this computer does not remember it"
    fi
    if [[ -z $try ]]; then
        [[ $(git -C "$root" branch --show-current) == main ]] || die "releases are made from main"
        [[ -z $(git -C "$root" status --porcelain --untracked-files=no) ]] || die "main has changes that are not committed"
        git -C "$root" fetch -q origin main
        [[ $(git -C "$root" rev-parse HEAD) == $(git -C "$root" rev-parse origin/main) ]] || die "main is not pushed"
        # Cargo knows three numbers only; a fourth came from NEXUS_VERSION.
        grep -qx "version = \"$(cut -d. -f1-3 <<<"$v")\"" "$root/Cargo.toml" || die "Cargo.toml has another version"
        case "$(gh release view "v$v" -R "$repo" --json isDraft -q .isDraft 2>/dev/null)" in
            true)
                only_our_iso "$v" "$iso" ||
                    die "a draft of v$v is on GitHub with other files; look at it, and delete it to start again"
                draft=true
                ;;
            # It stopped after that step the last time, or was on the channel Test.
            false) there=true ;;
        esac
        ssh -o BatchMode=yes "$server" "test -w $folder" || die "$server cannot be reached, or $folder not written"
    fi

    say "signing"
    mkdir "$work/debs" "$work/files"
    cp "$deb" "$work/debs/"
    sign 10 --news "$work/news.md" "$work/debs"
    ln -s "$deb" "$iso" "$work/files/"
    (cd "$work/files" && sha256sum ./*.deb ./*.iso | sed 's|\./||' >SHA256SUMS)
    gpg --homedir "$home/gnupg" --yes --local-user "$(key)" --armor --detach-sign \
        --output "$work/files/SHA256SUMS.asc" "$work/files/SHA256SUMS" || die "not signed; nothing was sent"

    say "uploading v$v"
    if $there; then
        echo "on GitHub already; the package there is compared with ours"
    elif [[ -n $try ]]; then
        mkdir -p "$hub/v$v"
        cp -L "$work/files"/* "$hub/v$v/"
    else
        # A draft until every file is there: nobody can see half a release.
        local how=create send=("$work/files"/*)
        if $draft; then how=edit send=("$work/files"/*.deb "$work/files"/SHA256SUMS*); fi
        gh release "$how" "v$v" -R "$repo" --draft --target "$(git -C "$root" rev-parse HEAD)" \
            --title "NexusOS $v" --notes-file <(tail -n +2 "$notes") >/dev/null
        gh release upload "v$v" -R "$repo" "${send[@]}"
        for f in "$work/files"/*; do
            [[ $(gh release view "v$v" -R "$repo" --json assets \
                -q ".assets[] | select(.name == \"${f##*/}\") | .size") == $(stat -L -c %s "$f") ]] ||
                die "${f##*/} did not arrive whole; the draft stays unpublished"
        done
        gh release edit "v$v" -R "$repo" --draft=false --latest >/dev/null
    fi
    same "$hub" "v$v/nexusos-$v.deb" "$deb" || die "GitHub gives another package than ours; no computer was told"
    if $there; then
        # What was a pre-release for the channel Test is one for everybody now.
        only_ours "$v" "$deb" "$iso" || die "the files of v$v on GitHub are not the ones tested here; no computer was told"
        gh release edit "v$v" -R "$repo" --title "NexusOS $v" --notes-file <(tail -n +2 "$notes") \
            --prerelease=false --latest >/dev/null
    fi

    say "telling the computers"
    send_list
    say "NexusOS $v is out for 10 % of the computers. Later: release.sh promote 50, then 100"
}

# A small version for people who test: only the channel "Test", and the ISO only
# where there is one.
# The list of all other computers is not touched. A later release takes its place.
publish_test() {
    local v="$1" dir deb iso notes was suite there=false
    [[ $v =~ ^[0-9]+\.[0-9]+\.[0-9]+\.[0-9]+$ ]] || die "a test version is like 0.1.1.1"
    dir="$(realpath "${2:?the folder with the package}")"
    deb="$dir/nexusos-$v.deb" iso="$dir/nexusos-$v-amd64.iso" notes="$root/docs/releases/$v.md"
    suites=(apt-index-test)

    say "looking at everything first"
    [[ -f $deb ]] || die "$deb is needed"
    [[ ! -f $iso ]] || (($(stat -c %s "$iso") < 2147483648)) || die "the ISO is over 2 GB, the limit of GitHub"
    [[ $(dpkg-deb -f "$deb" Package) == nexusos && $(dpkg-deb -f "$deb" Version) == "$v" ]] ||
        die "$deb is not nexusos $v"
    [[ -f $notes && $(head -1 "$notes") == "# NexusOS $v" ]] || die "$notes must begin with '# NexusOS $v'"
    dpkg-deb --fsys-tarfile "$deb" | tar -xO ./usr/share/nexusos/news.md >"$work/news.md"
    cmp -s "$notes" <(head -c "$(stat -c %s "$notes")" "$work/news.md") ||
        die "$notes was changed after the package was built"
    for suite in apt-index apt-index-test; do
        if [[ -f $now/$suite/Packages ]]; then
            is_newest "$suite"
            was="$(version_out "$suite")"
            dpkg --compare-versions "$v" gt "$was" || die "$was is out already; a new one needs a higher number"
        elif [[ -z $try ]] && curl -fsS -o /dev/null --max-time 20 "$site/$suite/InRelease" 2>/dev/null; then
            die "the server has a list, but this computer does not remember it"
        fi
    done
    if [[ -z $try ]]; then
        [[ -z $(git -C "$root" status --porcelain --untracked-files=no) ]] || die "there are changes that are not committed"
        git -C "$root" fetch -q origin
        [[ -n $(git -C "$root" branch -r --contains HEAD) ]] || die "this commit is not pushed"
        # It stopped after that step the last time: go on with the very same package.
        ! gh release view "v$v" -R "$repo" >/dev/null 2>&1 || there=true
        ssh -o BatchMode=yes "$server" "test -w $folder" || die "$server cannot be reached, or $folder not written"
    fi

    say "signing"
    mkdir "$work/debs" "$work/files"
    cp "$deb" "$work/debs/"
    sign 100 --news "$work/news.md" "$work/debs"
    ln -s "$deb" "$work/files/"
    if [[ -f $iso ]]; then
        ln -s "$iso" "$work/files/"
        (cd "$work/files" && sha256sum ./*.deb ./*.iso | sed 's|\./||' >SHA256SUMS)
        gpg --homedir "$home/gnupg" --yes --local-user "$(key)" --armor --detach-sign \
            --output "$work/files/SHA256SUMS.asc" "$work/files/SHA256SUMS" || die "not signed; nothing was sent"
    fi

    say "uploading v$v"
    if $there; then
        echo "on GitHub already; the package there is compared with ours"
    elif [[ -n $try ]]; then
        mkdir -p "$hub/v$v"
        cp -L "$work/files"/* "$hub/v$v/"
    else
        gh release create "v$v" -R "$repo" --prerelease --latest=false --target "$(git -C "$root" rev-parse HEAD)" \
            --title "NexusOS $v (test)" --notes-file <(echo "A test version, on the channel Test only."; tail -n +2 "$notes") \
            "$work/files"/* >/dev/null
    fi
    same "$hub" "v$v/nexusos-$v.deb" "$deb" || die "GitHub gives another package than ours; no computer was told"

    say "telling the computers on the channel Test"
    send_list
    say "NexusOS $v is out on the channel Test, for nobody else"
}

change() { # percent
    is_newest apt-index
    local v
    v="$(version_out apt-index)"
    # "Test" may be ahead with a version of its own; that one stays.
    [[ $(version_out apt-index-test) == "$v" ]] || suites=(apt-index)
    sign "$1" --version "$v"
    send_list
    if [[ $1 == 0 ]]; then say "$v is stopped"; else say "$v goes to $1 % of the computers"; fi
}

case "$1" in
    promote)
        [[ ${2:-} =~ ^[0-9]+$ && $2 -ge 1 && $2 -le 100 ]] || die "promote to how many percent, 1 to 100?"
        change "$2"
        ;;
    stop) change 0 ;;
    refresh)
        is_newest apt-index
        sign ""
        send_list
        ;;
    status)
        for a in "$site" "$hub"; do
            for l in "${suites[@]}"; do
                echo "$a $l"
                get "$a" "$l/InRelease" 2>/dev/null | sed -n 's/^\(Date\|Valid-Until\): /  &/p' || echo "  nothing"
                get "$a" "$l/Packages" 2>/dev/null | sed -n 's/^\(Version\|Phased-Update-Percentage\): /  &/p' || true
            done
        done
        ;;
    test) publish_test "${2:?a version}" "${3:-}" ;;
    [0-9]*) publish "$1" "${2:-}" ;;
    *) sed -n '2,21p' "$0"; exit 2 ;;
esac
