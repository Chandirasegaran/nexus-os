#!/usr/bin/python3
"""Stands in for nft in the remote desktop scenarios: keeps the rules of the
system's table in a file, one a line with its handle."""
import re
import sys

STATE = "/tmp/remote-nft"


def rules():
    try:
        return open(STATE).read().splitlines()
    except FileNotFoundError:
        return []


if "list" in sys.argv:
    print("table inet nexus_filter {\n chain input {")
    print("\n".join(rules()))
    print(" }\n}")
else:
    kept = rules()
    handle = 100
    for line in sys.stdin.read().splitlines():
        gone = re.match(r"delete rule .* handle (\d+)$", line)
        if gone:
            kept = [r for r in kept if not r.endswith(f"# handle {gone[1]}")]
        elif line.startswith("insert rule"):
            while any(r.endswith(f"# handle {handle}") for r in kept):
                handle += 1
            kept.append(f"  {line} # handle {handle}")
            handle += 1
    open(STATE, "w").write("".join(f"{r}\n" for r in kept))
