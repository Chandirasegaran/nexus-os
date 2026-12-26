#!/usr/bin/python3 -I
# Stands in for /usr/sbin/ip in the test container: keeps the rules and tables it
# is told about and prints them as iproute2 does. No kernel is touched.
import json
import os
import sys

# Other tests of the same container ask for addresses meanwhile: the real one answers.
if "addr" in sys.argv:
    os.execv("/usr/sbin/ip.real", ["ip", *sys.argv[1:]])

STATE = "/tmp/boost-ip.json"
try:
    with open(STATE) as f:
        state = json.load(f)
except FileNotFoundError:
    state = {"rules": [[0, "from all lookup local"], [32766, "from all lookup main"],
                       [32767, "from all lookup default"]], "tables": {}}
args = sys.argv[1:]
assert args.pop(0) == "-4"
kind, verb = args[0], args[1]
rest = args[2:]
if kind == "rule" and verb == "show":
    for priority, rule in sorted(state["rules"], key=lambda r: r[0]):
        print(f"{priority}:\t{rule}")
elif kind == "rule" and verb == "add":
    assert rest.pop(0) == "priority"
    rule = [int(rest[0]), " ".join(rest[1:])]
    if rule in state["rules"]:
        sys.exit("RTNETLINK answers: File exists")
    state["rules"].append(rule)
elif kind == "rule" and verb == "del":
    priority, text = int(rest[1]), " ".join(rest[2:])
    found = [r for r in state["rules"] if r[0] == priority and (not text or r[1] == text)]
    if not found:
        sys.exit("RTNETLINK answers: No such file or directory")
    state["rules"].remove(found[0])
elif kind == "route" and verb == "replace":
    at = rest.index("table")
    state["tables"][rest[at + 1]] = " ".join(rest[:at] + rest[at + 2:])
elif kind == "route" and verb == "flush":
    if state["tables"].pop(rest[1], None) is None:
        sys.exit("Error: ipv4: FIB table does not exist.")
elif kind == "route" and verb == "show" and rest[:2] == ["table", "main"]:
    print("default via 192.168.1.1 dev eth0 proto dhcp metric 100")
    print("default via 192.168.2.1 dev lo proto dhcp metric 600")
elif kind == "route" and verb == "show":
    print(state["tables"].get(rest[1], ""))
else:
    sys.exit(f"not faked: {args}")
with open(STATE, "w") as f:
    json.dump(state, f)
