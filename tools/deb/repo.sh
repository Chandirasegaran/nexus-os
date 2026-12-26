#!/usr/bin/env bash
# Make the signed index of the update source. It only writes files: it never
# uploads, copies to a server or talks to the network.
#
#   repo.sh --out DIR --key KEYID [options] DEBDIR     index the .deb files of DEBDIR
#   repo.sh --out DIR --key KEYID [options] --from OLD  sign an existing index again
#
#   --gnupg DIR        key home (default: gpg's own)
#   --channel NAME     stable (default) or test
#   --phase N          Phased-Update-Percentage, 0 to 100, for the newest version
#   --version V        with --from: the version whose phase --phase sets
#   --news FILE        the "What's new" text, listed in Release with its hash
#   --valid-days N     days until the index expires (default 30)
#
# DIR/index/apt-index[-test]/  Packages, Release, InRelease, Release.gpg, news.md
# DIR/packages/vVERSION/FILE   the packages, for the GitHub release of VERSION
#
# The index is a flat apt repository. Its packages are named vVERSION/FILE,
# relative to the address of the source. The files of a GitHub release have the
# same names, so that both addresses in mirrors.list can give them.
set -euo pipefail

die() { echo "repo.sh: $*" >&2; exit 2; }

out="" key="" gnupg="" channel=stable phase="" version="" news="" days=30 from="" debs=""
while [[ $# -gt 0 ]]; do
  case "$1" in
    --out) out="${2:?}"; shift 2 ;;
    --key) key="${2:?}"; shift 2 ;;
    --gnupg) gnupg="${2:?}"; shift 2 ;;
    --channel) channel="${2:?}"; shift 2 ;;
    --phase) phase="${2:?}"; shift 2 ;;
    --version) version="${2:?}"; shift 2 ;;
    --news) news="${2:?}"; shift 2 ;;
    --valid-days) days="${2:?}"; shift 2 ;;
    --from) from="${2:?}"; shift 2 ;;
    -*) die "unknown option $1" ;;
    *) debs="$1"; shift ;;
  esac
done
[[ -n $out && -n $key ]] || die "--out and --key are needed"
[[ $out != *:* ]] || die "--out is a local folder; this script does not publish"
case $channel in stable) suite=apt-index ;; test) suite=apt-index-test ;; *) die "channel is stable or test" ;; esac
[[ -z $phase || ($phase =~ ^[0-9]+$ && $phase -le 100) ]] || die "--phase is 0 to 100"
[[ $days =~ ^-?[0-9]+$ ]] || die "--valid-days is a number"
[[ -n $from || -n $debs ]] || die "name a folder of .deb files, or --from an index"

gpg=(gpg)
[[ -z $gnupg ]] || gpg+=(--homedir "$gnupg")
"${gpg[@]}" --list-secret-keys "$key" >/dev/null 2>&1 || die "no secret key $key"

name_ok() { [[ $1 =~ ^[A-Za-z0-9._-]+$ ]]; }

mkdir -p "$out/index" "$out/packages"
new="$out/index/$suite.new"
rm -rf "$new"
mkdir "$new"

if [[ -n $from ]]; then
  [[ -f $from/Packages ]] || die "no Packages in $from"
  cp "$from/Packages" "$new/Packages"
  # What was stopped is carried along, outside the index, so it can come back.
  [[ ! -f $from/Packages.stopped ]] || cp "$from/Packages.stopped" "$new/Packages.stopped"
  [[ -n $news || ! -f $from/news.md ]] || news="$from/news.md"
  if [[ -n $phase ]]; then
    [[ -n $version ]] || die "--phase with --from needs --version"
    touch "$new/Packages.stopped"
    if grep -qx "Version: $version" "$new/Packages.stopped"; then
      cat "$new/Packages.stopped" >>"$new/Packages"
      : >"$new/Packages.stopped"
    fi
    grep -qx "Version: $version" "$new/Packages" || die "version $version is not in the index"
    awk -v want="$version" -v phase="$phase" '
      BEGIN { RS = ""; FS = "\n" }
      {
        ours = 0
        for (i = 1; i <= NF; i++) if ($i == "Version: " want) ours = 1
        for (i = 1; i <= NF; i++)
          if (!(ours && $i ~ /^Phased-Update-Percentage:/)) print $i
        if (ours && phase < 100) print "Phased-Update-Percentage: " phase
        print ""
      }' "$new/Packages" >"$new/Packages.tmp"
    mv "$new/Packages.tmp" "$new/Packages"
    # apt still offers a version at 0 % to about one computer in a few hundred,
    # so a stopped version is also taken out of the index.
    if [[ $phase -eq 0 ]]; then
      awk -v want="Version: $version" 'BEGIN { RS = ""; FS = "\n"; ORS = "\n\n" }
        { for (i = 1; i <= NF; i++) if ($i == want) { print; next } }' "$new/Packages" >"$new/Packages.stopped"
      awk -v want="Version: $version" 'BEGIN { RS = ""; FS = "\n"; ORS = "\n\n" }
        { for (i = 1; i <= NF; i++) if ($i == want) next; print }' "$new/Packages" >"$new/Packages.tmp"
      mv "$new/Packages.tmp" "$new/Packages"
    fi
    [[ -s $new/Packages.stopped ]] || rm "$new/Packages.stopped"
  fi
else
  : >"$new/Packages"
  found=0
  for deb in "$debs"/*.deb; do
    [[ -f $deb ]] || continue
    file="${deb##*/}"
    name_ok "$file" || die "file name $file: only letters, digits, dot, underscore and minus"
    v="$(dpkg-deb -f "$deb" Version)"
    name_ok "$v" || die "version $v of $file cannot name a folder"
    mkdir -p "$out/packages/v$v"
    cp "$deb" "$out/packages/v$v/$file"
    {
      dpkg-deb -f "$deb"
      echo "Filename: v$v/$file"
      echo "Size: $(stat -c %s "$deb")"
      echo "SHA256: $(sha256sum "$deb" | cut -d' ' -f1)"
      [[ -z $phase || $phase -ge 100 ]] || echo "Phased-Update-Percentage: $phase"
      echo
    } >>"$new/Packages"
    found=1
  done
  [[ $found == 1 ]] || die "no .deb files in $debs"
fi

gzip -n -9 -c "$new/Packages" >"$new/Packages.gz"
files=(Packages Packages.gz)
if [[ -n $news ]]; then
  cp "$news" "$new/news.md"
  files+=(news.md)
fi

stamp() { LC_ALL=C date -u -d "$1" '+%a, %d %b %Y %H:%M:%S UTC'; }
{
  echo "Origin: NexusOS"
  echo "Label: NexusOS"
  # apt wants the folder's name here, or it warns "Conflicting distribution".
  # Not as "Codename": apt refuses a list whose Codename changed, and every
  # computer with the older list would get no more updates. Suite may change.
  echo "Suite: $suite"
  echo "Architectures: amd64 all"
  echo "Date: $(stamp now)"
  echo "Valid-Until: $(stamp "now + $days days")"
  echo "SHA256:"
  for f in "${files[@]}"; do
    echo " $(sha256sum "$new/$f" | cut -d' ' -f1) $(stat -c %s "$new/$f") $f"
  done
} >"$new/Release"

sign=("${gpg[@]}" --yes --digest-algo SHA256 --local-user "$key")
"${sign[@]}" --clearsign --output "$new/InRelease" "$new/Release"
"${sign[@]}" --armor --detach-sign --output "$new/Release.gpg" "$new/Release"
chmod 644 "$new"/*

# The new index takes the old one's place in one step, or not at all.
old="$out/index/$suite"
[[ ! -e $old ]] || mv "$old" "$old.old"
mv "$new" "$old"
rm -rf "$old.old"
echo "index: $old"
