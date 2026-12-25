#!/usr/bin/env bash
# Settings > System > Boot menu against a fake org.nexusos.Boot1: the menu is
# shown, order, default, name, hiding, time and look are collected, and only
# Apply sends them. A refusal is said and nothing is lost. The real service is
# tried in a virtual machine (tools/iso/boot_menu_test.py).
source "$(dirname "$0")/lib.sh"
if ! python3 -c 'import dbusmock' 2>/dev/null; then
    echo "SKIP [$name]: no python3-dbusmock in this image"
    exit 0
fi
source "$(dirname "$0")/settings.bash"
source "$(dirname "$0")/settings-mocks.bash"
printf '[appearance]\ndark = true\n' >"$conf"
export NEXUS_BOOT=1

python3 -m dbusmock --system org.nexusos.Boot1 /org/nexusos/Boot1 org.nexusos.Boot1 >>"$out/mock-boot.log" 2>&1 &
python3 - "$out" <<'NX_PY_END'
import json, sys, time, dbus
out = sys.argv[1]
bus = dbus.SystemBus()
for _ in range(200):
    if bus.name_has_owner("org.nexusos.Boot1"):
        break
    time.sleep(0.05)
nexus, windows = "gnulinux-simple-aaaa", "osprober-efi-4C1B-A5EC"
entries = [
    {"key": nexus, "title": "NexusOS GNU/Linux", "kind": "nexus", "restart": False},
    {"key": windows, "title": "Windows Boot Manager (on /dev/vda1)", "kind": "windows", "restart": True},
    {"key": "uefi-firmware", "title": "UEFI Firmware Settings", "kind": "firmware", "restart": True},
]
state = {"entries": entries, "applied": False, "unreadable": False, "writes": True, "uefi": True,
         "first": "Windows Boot Manager", "nexus_first": False,
         "choices": {"version": 1, "order": [e["key"] for e in entries], "hidden": [], "names": {}, "default": "",
                     "timeout": 5, "look": "accent", "large": False, "older": True, "safe": False, "words": ""}}
open(out + "/state.json", "w").write(json.dumps(state))
mock = dbus.Interface(bus.get_object("org.nexusos.Boot1", "/org/nexusos/Boot1"), "org.freedesktop.DBus.Mock")
found = json.dumps([{"key": windows, "name": "Windows Boot Manager", "kind": "windows", "status": "here"},
                    {"key": "osprober-gnulinux-simple-bbbb", "name": "Debian 13", "kind": "linux", "status": "new"}])
mock.AddMethods("org.nexusos.Boot1", [
    ("State", "", "s", f"ret = open('{out}/state.json').read()"),
    ("Apply", "s", "",
     "import os, json\n"
     f"if os.path.exists('{out}/refuse'):\n"
     "    raise dbus.exceptions.DBusException('no', name='org.freedesktop.DBus.Error.AccessDenied')\n"
     f"open('{out}/applied.json', 'w').write(str(args[0]))\n"
     f"s = json.load(open('{out}/state.json'))\n"
     "s['choices'] = json.loads(str(args[0])); s['applied'] = True\n"
     f"open('{out}/state.json', 'w').write(json.dumps(s))"),
    ("RestartInto", "s", "s", f"open('{out}/restart', 'w').write(str(args[0])); ret = ''"),
    ("Scan", "", "s", f"ret = '''{found}'''"),
    ("PutFirst", "", "", f"open('{out}/first', 'w').write('asked')"),
    ("Restore", "", "", f"open('{out}/restored', 'w').write('asked')"),
])
NX_PY_END

N=boot:gnulinux-simple-aaaa W=boot:osprober-efi-4C1B-A5EC
applied() { python3 -c 'import json,sys; print(eval(sys.argv[2], {"c": json.load(open(sys.argv[1]))}))' "$out/applied.json" "$1"; }
order() { st "','.join(x['id'].split(':')[1][:6] for x in a['rows'] if x['id'].startswith('boot:'))"; }

start_comp a
start --page boot
is "the page" boot 'a["page"]'
expect "the menu as it is" gnulin,osprob,uefi-f order
expect "a picture of it" "Boot(4)" st 'a["head"]'
is "nothing to apply yet" false '"boot-apply" in r'
value "the waiting time" 5 boot-time
sleep 0.5
shot page

# The keyboard: move, name, start by default, hide.
go boot "$W"
key alt+Up
expect "Alt+Up moves it" osprob,gnulin,uefi-f order
is "the keyboard stays on it" "$W" 'a["focus"]'
is "now there is something to apply" true '"boot-apply" in r'
[[ -e $out/applied.json ]] && fail "sent before Apply"
key Right Right Return # Default
is "starts by default" true '"starts by default" in r["'"$W"'"]["help"]'
key Return # the third button is Rename now
is "the name is asked for" "Name in the boot menu" 'a["sheet"]["title"]'
key ctrl+a
xdotool type --delay 20 "Windows 11"
sleep 0.3
key Return
is "renamed" "Windows 11" 'r["'"$W"'"]["name"]'
go boot boot-time
key Right Right
value "seven seconds" 7 boot-time
sleep 0.3
shot changed
pass "order, default, name and time are collected"

# Dragging a row onto another.
go boot "$W"
read -r x1 y1 < <(st "'%d %d' % (r['$W']['x'] - 400, r['$W']['y'])")
read -r x2 y2 < <(st "'%d %d' % (r['$N']['x'] - 400, r['$N']['y'])")
read -r wx wy < <(origin)
xdotool mousemove $((wx + x1)) $((wy + y1)) mousedown 1
sleep 0.2
xdotool mousemove $((wx + x2)) $((wy + y2))
sleep 0.2
xdotool mouseup 1
expect "dragged below" gnulin,osprob,uefi-f order
pass "dragging moves an entry"

# A refusal keeps the choices on the page.
: >"$out/refuse"
go boot boot-apply
key Right Return
sleep 1
[[ -e $out/applied.json ]] && fail "a refused Apply was written"
value "still chosen" 7 boot-time
is "still to apply" true '"boot-apply" in r'
shot refused
rm "$out/refuse"
go boot boot-apply
key Right Return
for _ in $(seq 60); do [[ -e $out/applied.json ]] && break; sleep 0.1; done
expect "the time" 7 applied 'c["timeout"]'
expect "the default" osprober-efi-4C1B-A5EC applied 'c["default"]'
expect "the name" "Windows 11" applied 'c["names"]["osprober-efi-4C1B-A5EC"]'
is "nothing left to apply" false '"boot-apply" in r'
pass "Apply sends everything at once, and a refusal is said"

go boot boot-scan
key Return
is "what was found" "New: Apply adds it" 'r["boot-found:osprober-gnulinux-simple-bbbb"]["value"]'
go boot "boot-restart:osprober-efi-4C1B-A5EC"
key Return
is "asked first" "Restart now?" 'a["sheet"]["title"]'
[[ -e $out/restart ]] && fail "restarted without asking"
shot restart-asked
key Escape
go boot boot-restore
key Return
key Return
for _ in $(seq 60); do [[ -e $out/restored ]] && break; sleep 0.1; done
[[ -e $out/restored ]] || fail "Restore did not reach the service"
pass "scan, restart into and restore"
sleep 0.5
shot end
