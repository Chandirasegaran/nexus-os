#!/usr/bin/env python3
"""pam_walk.py SERVICE_FILE USER WORK SPY_FILE: walk through greetd's PAM file as
postinst writes it, with real libpam, in every state of its modules and with
every kind of answer. WORK holds the sockets of keyring_mocks.py. Writes one
/etc/pam.d/nexus-walk-* for each state; removes them after. The password of
USER is read from standard input."""
import itertools
import os
import subprocess
import sys
from concurrent.futures import ThreadPoolExecutor

source, user, work, spy = sys.argv[1:5]
password = sys.stdin.buffer.read()
text = open(source).read()
here = os.path.dirname(os.path.abspath(__file__))
seen = os.path.join(work, "seen")

ANSWERS = {
    "password": password,
    "wrong": b"something else",
    "pin": b"\x012468",
    "wrong pin": b"\x011111",
    "face": b"\x02",
    "nothing": b"",
    "pin unmarked": b"2468",
    "password as pin": b"\x01" + password,
}
STATES = {
    "face": ["yes", "no", "dead", "gone"],
    "pin": ["there", "gone"],
    "keyring": ["there", "gone"],
    "gnome": ["there", "gone"],
    "authd": ["holds", "holds none", "dead"],
}


def service(number, state):
    lines = []
    for line in text.splitlines():
        words = line.split()
        if "pam_nexus_face.so" in words:
            line += f" socket={work}/faced-{state['face']}.sock"
            if state["face"] == "gone":
                line = line.replace("pam_nexus_face.so", "pam_nx_missing.so")
        for module, key in (("pam_nexus_pin.so", "pin"), ("pam_nexus_keyring.so", "keyring")):
            if module in words:
                authd = {"holds": "yes", "holds none": "no", "dead": "dead"}[state["authd"]]
                line += f" socket={work}/authd-{authd}.sock"
                if state[key] == "gone":
                    line = line.replace(module, "pam_nx_missing.so")
        if "pam_gnome_keyring.so" in words and words[0].lstrip("-") == "auth":
            label = "after" if words[0].startswith("-") else "ours"
            module = f"{spy} {seen} {label}" if state["gnome"] == "there" else "pam_nx_missing.so"
            line = f"auth optional {module}"
        lines.append(line)
    lines.append(f"account optional {spy} {seen} account")
    name = f"nexus-walk-{number}"
    with open(f"/etc/pam.d/{name}", "w") as out:
        out.write("\n".join(lines) + "\n")
    return name


def run(case):
    name, state, kind = case
    said = subprocess.run(
        [sys.executable, "-I", os.path.join(here, "pam_run.py"), name, user],
        input=ANSWERS[kind], capture_output=True, timeout=120,
    ).stdout.decode()
    return state, kind, dict(w.split("=") for w in said.split())


states = [dict(zip(STATES, v)) for v in itertools.product(*STATES.values())]
names = [service(n, s) for n, s in enumerate(states)]
try:
    cases = [(n, s, k) for n, s in zip(names, states) for k in ANSWERS]
    with ThreadPoolExecutor(48) as pool:
        results = list(pool.map(run, cases))
finally:
    for n in names:
        os.unlink(f"/etc/pam.d/{n}")

tokens = {}
if os.path.exists(seen):
    for line in open(seen):
        pid, label, phase, token = line.split()
        tokens.setdefault(pid, []).append((label, phase, token))

faults, table = [], {}
for state, kind, got in results:
    pin = state["pin"] == "there" and state["authd"] != "dead"
    face = state["face"] == "yes"
    by = "password" if kind == "password" else "pin" if kind == "pin" and pin else "face" if kind == "face" and face else None
    allowed = by is not None
    here_is = got.get("auth") == "0"
    what = f"{state} {kind!r}"
    if here_is != allowed:
        faults.append(f"{what}: let in is {here_is}, wanted {allowed} ({got})")
        continue
    if allowed and (got["account"], got["cred"]) != ("0", "0"):
        faults.append(f"{what}: account or credentials failed ({got})")
    of = tokens.get(got["pid"], [])
    gnome = [(label, t) for label, phase, t in of if phase == "auth"]
    want = []
    if by == "password" and state["gnome"] == "there":
        want = [("after", password.hex())]
    opens = by in ("pin", "face") and state["keyring"] == "there" and state["authd"] == "holds"
    if opens and state["gnome"] == "there":
        want = [("ours", password.hex())]
    # The one thing that must never happen: anything but the password there.
    if any(t != password.hex() for _, t in gnome):
        faults.append(f"{what}: the keyring module was given another token: {gnome}")
    elif gnome != want:
        faults.append(f"{what}: keyring module saw {gnome}, wanted {want}")
    # libpam wipes the token when authentication ends.
    if any(t != "none" for label, phase, t in of if phase == "account"):
        faults.append(f"{what}: the account phase sees a token: {of}")
    if state == dict(zip(STATES, ("yes", "there", "there", "there", "holds"))):
        table[kind] = f"{'in by ' + by if by else 'refused':16} keyring: {'password' if gnome else 'not run'}"

for kind, row in table.items():
    print(f"  {kind:18} {row}")
print(f"{len(results)} cases, {sum(r[2].get('auth') == '0' for r in results)} let in, {len(faults)} faults")
for fault in faults[:20]:
    print("FAULT", fault)
sys.exit(bool(faults))
