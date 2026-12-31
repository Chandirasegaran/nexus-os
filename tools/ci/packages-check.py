#!/usr/bin/env python3
"""Check every Debian package of an image against Debian's security tracker.

    packages-check.py --iso nexusos-0.1.2-amd64.iso
    packages-check.py --packages LIST|STATUS [--data data.json] [--backports Sources]

LIST has one package a line: "package version source [source-version]", as
    dpkg-query -W -f='${Package} ${Version} ${source:Package} ${source:Version}\\n'
prints it; a dpkg status file works too. Without --data and --backports both are
fetched. Accepted problems, each with a reason, are in packages-accepted.txt
beside this file (docs/upgrades.md).

Exit 0: a release may go on. 1: it must not: a fix exists that the image lacks,
or a problem of high urgency has no fix and no written reason. 2: the check
could not be made.

Only the Python standard library. Its tests: packages_check_test.py.
"""
import argparse
import json
import lzma
import os
import re
import subprocess
import sys
import tempfile
import urllib.request

RELEASE = "trixie"
TRACKER = "https://security-tracker.debian.org/tracker/data/json"
BACKPORTS = [
    f"https://deb.debian.org/debian/dists/{RELEASE}-backports/{part}/source/Sources.xz"
    for part in ("main", "non-free-firmware")
]
URGENCIES = ["high", "medium", "low", "not yet assigned", "end-of-life", "unimportant"]


class CannotCheck(Exception):
    pass


# --- Debian versions (deb-version(7)) ---

def _order(c):
    if c == "~":
        return -1
    if c.isalpha():
        return ord(c)
    return ord(c) + 256


def _compare_part(a, b):
    while a or b:
        x = re.match(r"\D*", a).group()
        y = re.match(r"\D*", b).group()
        a, b = a[len(x):], b[len(y):]
        for i in range(max(len(x), len(y))):
            p = _order(x[i]) if i < len(x) else 0
            q = _order(y[i]) if i < len(y) else 0
            if p != q:
                return -1 if p < q else 1
        x = re.match(r"\d*", a).group()
        y = re.match(r"\d*", b).group()
        a, b = a[len(x):], b[len(y):]
        p, q = int(x or 0), int(y or 0)
        if p != q:
            return -1 if p < q else 1
    return 0


def _split(version):
    epoch, colon, rest = version.partition(":")
    if not colon:
        epoch, rest = "0", version
    upstream, dash, revision = rest.rpartition("-")
    if not dash:
        upstream, revision = rest, ""
    return int(epoch), upstream, revision


def compare(a, b):
    """-1, 0 or 1, as dpkg --compare-versions orders them."""
    (ea, ua, ra), (eb, ub, rb) = _split(a), _split(b)
    if ea != eb:
        return -1 if ea < eb else 1
    return _compare_part(ua, ub) or _compare_part(ra, rb)


# --- what is on the image ---

def read_packages(text):
    """[(package, version, source, source version)] of a list or a dpkg status."""
    found = []
    if re.search(r"^Package: ", text, re.M):
        for block in text.split("\n\n"):
            field = dict(re.findall(r"^([\w-]+): *(.*)$", block, re.M))
            if "Package" not in field or not field.get("Status", "").endswith(" installed"):
                continue
            source, _, rest = field.get("Source", field["Package"]).partition(" ")
            found.append((field["Package"], field["Version"], source, rest.strip("()") or field["Version"]))
    else:
        for line in text.splitlines():
            words = line.split()
            if not words or words[0].startswith("#"):
                continue
            if len(words) not in (3, 4):
                raise CannotCheck(f"not a package line: {line!r}")
            found.append((words[0], words[1], words[2], words[-1] if len(words) == 4 else words[1]))
    if not found:
        raise CannotCheck("no installed package in the list")
    return found


def from_iso(iso):
    with tempfile.TemporaryDirectory() as work:
        squash = os.path.join(work, "filesystem.squashfs")
        root = os.path.join(work, "root")
        try:
            subprocess.run(["xorriso", "-osirrox", "on", "-indev", os.path.abspath(iso),
                            "-extract", "/live/filesystem.squashfs", squash],
                           check=True, capture_output=True)
            subprocess.run(["unsquashfs", "-no-progress", "-d", root, squash, "var/lib/dpkg/status"],
                           check=True, capture_output=True)
            status = os.path.join(root, "var/lib/dpkg/status")
            if os.path.islink(status):
                raise CannotCheck("the package list in the ISO is a link")
            with open(status, encoding="utf-8", errors="replace") as f:
                return f.read()
        except FileNotFoundError as e:
            raise CannotCheck(f"{e.filename} is missing: apt install xorriso squashfs-tools") from e
        except subprocess.CalledProcessError as e:
            raise CannotCheck(f"{e.cmd[0]} could not read {iso}") from e


def foreign(package):
    """Packages Debian's list says nothing about, because they are not Debian's."""
    if package == "nexusos":
        return "NexusOS"
    if package == "firefox" or package.startswith("firefox-l10n-"):
        return "Mozilla"
    return None


def tracker_name(source, version, source_version):
    """The name and version the tracker knows. The signed kernel is built from
    "linux", and its own source version is written another way."""
    if source.startswith("linux-signed"):
        return "linux", version
    return source, source_version


# --- what is known against it ---

def backported(version):
    """The version a backport was made from, or None for any other version."""
    base = re.sub(r"~bpo\d+\+\d+$", "", version)
    return None if base == version else base


def judge(version, entry, newest_backport):
    """(kind, urgency, note) of one CVE for one installed source, or None.

    kind: "update" (there is a fix and the image lacks it), "waiting" (Debian
    fixed it in unstable, backports has no such version yet), "open" (no fix)
    or "minor" (no fix needed here by Debian's own decision)."""
    releases = entry.get("releases", {})
    stable = releases.get(RELEASE)
    if stable is None:
        return None  # trixie never had it
    if stable.get("fixed_version") == "0":
        return None  # not affected
    urgency = stable.get("urgency", "not yet assigned")
    base = backported(version)
    if base is not None:
        # A backport has the code of testing or unstable, not of trixie.
        newer = releases.get("sid") or releases.get("forky")
        if newer is not None:
            urgency = newer.get("urgency", urgency)
            fixed = newer.get("fixed_version")
            if newer.get("status") == "resolved" and fixed:
                if fixed == "0" or compare(base, fixed) >= 0:
                    return None
                if newest_backport and compare(backported(newest_backport) or newest_backport, fixed) >= 0:
                    return "update", urgency, f"backports has {newest_backport}"
                return "waiting", urgency, f"fixed in unstable {fixed}"
            return _unfixed(urgency, newer)
    if stable.get("status") == "resolved" and stable.get("fixed_version"):
        if compare(version, stable["fixed_version"]) >= 0:
            return None
        return "update", urgency, f"fixed in {stable['fixed_version']}"
    return _unfixed(urgency, stable)


def _unfixed(urgency, release):
    if urgency == "unimportant":
        return "minor", urgency, "unimportant"
    if urgency == "end-of-life":
        return "open", urgency, "no security support"
    if "nodsa" in release:
        why = release.get("nodsa_reason") or "no-dsa"
        return "minor", urgency, f"Debian: {why}"
    return "open", urgency, "no fix yet"


def read_accepted(text):
    accepted = {}
    for number, line in enumerate(text.splitlines(), 1):
        words = line.split(None, 2)
        if not words or words[0].startswith("#"):
            continue
        if len(words) < 3 or not re.fullmatch(r"\*|(CVE|TEMP)-[\w-]+", words[1]):
            raise CannotCheck(f"accepted list, line {number}: source, CVE or *, and a reason")
        accepted[(words[0], words[1])] = words[2]
    return accepted


def check(packages, data, accepted, backports):
    """(rows, stale entries, packages not covered). A row is a dict."""
    if not any(RELEASE in cve.get("releases", {}) for source in data.values() for cve in source.values()):
        raise CannotCheck(f"the tracker data says nothing about {RELEASE}")
    installed, outside = {}, []
    for package, version, source, source_version in packages:
        if foreign(package):
            outside.append(f"{package} {version} ({foreign(package)})")
            continue
        name, v = tracker_name(source, version, source_version)
        installed.setdefault((name, v), package)
    rows, used = [], set()
    for (source, version) in sorted(installed):
        for cve, entry in sorted(data.get(source, {}).items()):
            result = judge(version, entry, backports.get(source))
            if result is None:
                continue
            kind, urgency, note = result
            reason = accepted.get((source, cve))
            if reason:
                used.add((source, cve))
            elif kind in ("open", "waiting") and (source, "*") in accepted:
                # "*" never covers a fix that could be installed.
                reason = accepted[(source, "*")]
                used.add((source, "*"))
            rows.append({"source": source, "version": version, "cve": cve, "kind": kind,
                         "urgency": urgency, "note": note, "reason": reason})
    return rows, sorted(set(accepted) - used), outside


def stops(row):
    if row["reason"]:
        return False
    # "waiting" cannot be installed: it needs a reason like any open problem.
    return row["kind"] == "update" or (row["kind"] in ("open", "waiting") and row["urgency"] == "high")


def report(rows, stale, outside, count, everything=False):
    def rank(row):
        u = row["urgency"]
        return (URGENCIES.index(u) if u in URGENCIES else len(URGENCIES), row["source"], row["cve"])

    def line(row):
        print(f"  {row['source']:<24} {row['cve']:<18} {row['urgency']:<16} {row['note']}")

    print(f"{count} packages checked against Debian's security list for {RELEASE}")
    stopping = sorted((r for r in rows if stops(r)), key=rank)
    if stopping:
        print(f"\nStops the release ({len(stopping)}):")
        for row in stopping:
            line(row)
    needs = [r for r in rows if r["kind"] in ("open", "waiting") and not r["reason"] and not stops(r)]
    if needs:
        print(f"\nNo fix to install, and no reason written yet ({len(needs)}):")
        if everything:
            for row in sorted(needs, key=rank):
                line(row)
        else:
            for source in sorted({r["source"] for r in needs}):
                mine = sorted((r for r in needs if r["source"] == source), key=rank)
                more = f" and {len(mine) - 3} more" if len(mine) > 3 else ""
                print(f"  {source:<24} {', '.join(r['cve'] for r in mine[:3])}{more}"
                      f" (highest: {mine[0]['urgency']})")
    accepted = sum(1 for r in rows if r["reason"])
    minor = [r for r in rows if r["kind"] == "minor" and not r["reason"]]
    print(f"\nAccepted with a reason: {accepted}. Unimportant, or left open by Debian itself: {len(minor)}.")
    if everything:
        for row in sorted(minor, key=rank):
            line(row)
    for source, cve in stale:
        print(f"Accepted entry that no longer applies, remove it: {source} {cve}")
    if outside:
        print(f"Not covered by Debian's list, check by hand: {', '.join(outside)}")


def fetch(url):
    request = urllib.request.Request(url, headers={"User-Agent": "packages-check"})
    try:
        with urllib.request.urlopen(request, timeout=300) as answer:
            return answer.read()
    except OSError as e:
        raise CannotCheck(f"{url} could not be fetched: {e}") from e


def read_sources(text):
    """{source: newest version} of an apt Sources file."""
    newest = {}
    for block in text.split("\n\n"):
        field = dict(re.findall(r"^(Package|Version): *(\S+)$", block, re.M))
        if len(field) == 2:
            name, version = field["Package"], field["Version"]
            if name not in newest or compare(version, newest[name]) > 0:
                newest[name] = version
    return newest


def main(argv=None):
    p = argparse.ArgumentParser(description="Packages of an image against Debian's security tracker.")
    what = p.add_mutually_exclusive_group(required=True)
    what.add_argument("--iso")
    what.add_argument("--packages")
    p.add_argument("--data", help="the tracker's JSON, instead of fetching it")
    p.add_argument("--backports", help="Sources of trixie-backports, instead of fetching them")
    p.add_argument("--accepted", default=os.path.join(os.path.dirname(os.path.abspath(__file__)),
                                                     "packages-accepted.txt"))
    p.add_argument("--all", action="store_true", help="one line for every problem")
    args = p.parse_args(argv)

    def read(path):
        with open(path, encoding="utf-8", errors="replace") as f:
            return f.read()

    try:
        packages = read_packages(from_iso(args.iso) if args.iso else read(args.packages))
        with open(args.accepted, encoding="utf-8") as f:
            accepted = read_accepted(f.read())
        data = json.loads(read(args.data) if args.data else fetch(TRACKER))
        if args.backports:
            backports = read_sources(read(args.backports))
        elif any(backported(v) for _, v, _, _ in packages):
            backports = read_sources("\n\n".join(lzma.decompress(fetch(u)).decode() for u in BACKPORTS))
        else:
            backports = {}
        rows, stale, outside = check(packages, data, accepted, backports)
    except (CannotCheck, OSError, ValueError, lzma.LZMAError) as e:
        print(f"packages-check: not checked: {e}", file=sys.stderr)
        return 2
    report(rows, stale, outside, len(packages), args.all)
    return 1 if any(stops(r) for r in rows) else 0


if __name__ == "__main__":
    sys.exit(main())
