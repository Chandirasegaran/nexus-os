#!/usr/bin/env python3
"""Tests of packages-check.py, with small made-up data and no network.

    python3 -B tools/ci/packages_check_test.py
"""
import contextlib
import importlib.util
import io
import json
import os
import shutil
import subprocess
import tempfile
import unittest

_spec = importlib.util.spec_from_file_location(
    "packages_check", os.path.join(os.path.dirname(os.path.abspath(__file__)), "packages-check.py"))
pc = importlib.util.module_from_spec(_spec)
_spec.loader.exec_module(pc)


def rel(status="open", urgency="low", fixed=None, **more):
    entry = {"status": status, "urgency": urgency, **more}
    if fixed is not None:
        entry["fixed_version"] = fixed
    return entry


DATA = {
    "openssl": {
        "CVE-1": {"releases": {"trixie": rel("resolved", "medium", "3.5.1-1+deb13u2")}},
        "CVE-2": {"releases": {"trixie": rel("open", "high")}},
        "CVE-3": {"releases": {"trixie": rel("open", "unimportant")}},
        "CVE-4": {"releases": {"trixie": rel("open", nodsa="Minor issue", nodsa_reason="ignored")}},
        "CVE-5": {"releases": {"trixie": rel("resolved", "low", "0")}},
        "CVE-6": {"releases": {"sid": rel("open", "high")}},
        "CVE-7": {"releases": {"trixie": rel("open", "end-of-life")}},
    },
    "linux": {
        "CVE-10": {"releases": {"trixie": rel("resolved", "high", "6.12.50-1"), "sid": rel("resolved", "high", "7.3.5-1")}},
        "CVE-11": {"releases": {"trixie": rel("open"), "sid": rel("resolved", "low", "7.3.10-1")}},
        "CVE-12": {"releases": {"trixie": rel("resolved", "low", "6.12.50-1"), "sid": rel("open", "medium")}},
    },
}
LIST = """\
libssl3t64 3.5.1-1+deb13u1 openssl
linux-image-7.3.8+deb13-amd64 7.3.8-1~bpo13+1 linux-signed-amd64 7.3.8+1~bpo13+1
firefox 162.0.2~build1 firefox
nexusos 0.1.2.1 nexusos
"""


def rows(accepted="", backports=None, packages=LIST):
    found, stale, outside = pc.check(pc.read_packages(packages), DATA, pc.read_accepted(accepted), backports or {})
    return {r["cve"]: r for r in found}, stale, outside


class Versions(unittest.TestCase):
    ORDERED = [
        "1.0~~", "1.0~rc1", "1.0", "1.0-1~bpo13+1", "1.0-1", "1.0-1+deb13u1", "1.0-1+deb13u10",
        "1.0-2", "1.0a", "1.0+dfsg", "1.0.1", "1.9", "1.10", "1:0.1", "2:0",
    ]

    def test_order(self):
        for i, a in enumerate(self.ORDERED):
            for j, b in enumerate(self.ORDERED):
                self.assertEqual(pc.compare(a, b), (i > j) - (i < j), (a, b))

    def test_equal_in_other_words(self):
        self.assertEqual(pc.compare("0:1.0", "1.0"), 0)
        self.assertEqual(pc.compare("1.001", "1.1"), 0)

    @unittest.skipUnless(shutil.which("dpkg"), "no dpkg here")
    def test_as_dpkg_says(self):
        for a, b in zip(self.ORDERED, self.ORDERED[1:]):
            subprocess.run(["dpkg", "--compare-versions", a, "lt", b], check=True)


class Check(unittest.TestCase):
    def test_a_fix_the_image_lacks_stops(self):
        found, _, _ = rows()
        self.assertEqual(found["CVE-1"]["kind"], "update")
        self.assertTrue(pc.stops(found["CVE-1"]))

    def test_an_installed_fix_is_silent(self):
        found, _, _ = rows(packages="libssl3t64 3.5.1-1+deb13u2 openssl\n")
        self.assertNotIn("CVE-1", found)

    def test_what_debian_says(self):
        found, _, _ = rows()
        self.assertTrue(pc.stops(found["CVE-2"]))
        self.assertEqual(found["CVE-3"]["kind"], "minor")
        self.assertEqual(found["CVE-4"]["note"], "Debian: ignored")
        self.assertNotIn("CVE-5", found)  # not affected
        self.assertNotIn("CVE-6", found)  # not in trixie
        self.assertEqual(found["CVE-7"]["note"], "no security support")

    def test_the_signed_backports_kernel(self):
        found, _, _ = rows()
        self.assertNotIn("CVE-10", found)  # 7.3.8 has the fix of 7.3.5
        self.assertEqual(found["CVE-11"]["kind"], "waiting")
        self.assertFalse(pc.stops(found["CVE-11"]))
        self.assertEqual(found["CVE-12"]["kind"], "open")  # trixie's fix says nothing about 7.3
        found, _, _ = rows(backports={"linux": "7.3.10-1~bpo13+1"})
        self.assertEqual(found["CVE-11"]["kind"], "update")

    def test_other_sources_are_named(self):
        _, _, outside = rows()
        self.assertEqual(outside, ["firefox 162.0.2~build1 (Mozilla)", "nexusos 0.1.2.1 (NexusOS)"])

    def test_accepted(self):
        found, stale, _ = rows("openssl CVE-2 why\nopenssl CVE-99 gone\nvim * gone\n")
        self.assertFalse(pc.stops(found["CVE-2"]))
        self.assertEqual(stale, [("openssl", "CVE-99"), ("vim", "*")])

    def test_star_never_covers_a_fix(self):
        found, _, _ = rows("openssl * no fix yet\n")
        self.assertFalse(pc.stops(found["CVE-2"]))
        self.assertTrue(pc.stops(found["CVE-1"]))

    def test_an_entry_needs_a_reason(self):
        with self.assertRaises(pc.CannotCheck):
            pc.read_accepted("openssl CVE-2\n")

    def test_status_file(self):
        status = ("Package: a\nStatus: install ok installed\nVersion: 2-1+b1\nSource: s (2-1)\n\n"
                  "Package: gone\nStatus: deinstall ok config-files\nVersion: 1\n")
        self.assertEqual(pc.read_packages(status), [("a", "2-1+b1", "s", "2-1")])

    def test_newest_of_sources(self):
        text = "Package: linux\nVersion: 7.3.10-1~bpo13+1\n\nPackage: linux\nVersion: 7.3.8-1~bpo13+1\n"
        self.assertEqual(pc.read_sources(text), {"linux": "7.3.10-1~bpo13+1"})


class Command(unittest.TestCase):
    def run_main(self, data, listed=LIST, accepted=""):
        with tempfile.TemporaryDirectory() as d:
            paths = {}
            for name, text in (("list", listed), ("data", data), ("accepted", accepted), ("sources", "")):
                paths[name] = os.path.join(d, name)
                with open(paths[name], "w", encoding="utf-8") as f:
                    f.write(text)
            out = io.StringIO()
            with contextlib.redirect_stdout(out), contextlib.redirect_stderr(out):
                code = pc.main(["--packages", paths["list"], "--data", paths["data"],
                                "--accepted", paths["accepted"], "--backports", paths["sources"]])
            return code, out.getvalue()

    def test_exit_codes(self):
        code, out = self.run_main(json.dumps(DATA))
        self.assertEqual(code, 1, out)
        self.assertIn("CVE-1", out)
        code, out = self.run_main(json.dumps(DATA), accepted="openssl CVE-1 a\nopenssl CVE-2 b\n")
        self.assertEqual(code, 0, out)

    def test_a_check_that_could_not_be_made_is_not_a_pass(self):
        for data, listed in (("{}", LIST), ("<html>", LIST), (json.dumps(DATA), ""), (json.dumps(DATA), "a b\n")):
            code, out = self.run_main(data, listed)
            self.assertEqual(code, 2, out)


if __name__ == "__main__":
    unittest.main()
