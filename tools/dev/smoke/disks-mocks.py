"""A stand-in UDisks2 for disk-warnings.sh, on the scenario's own bus: disks
with the properties and types of udisks 2.10 (Drive, Drive.Ata,
NVMe.Controller), as the real daemon names them. Nothing of the host's.

  drive NAME MODEL GB PART MOUNT|- ata|nvme|none
  set NAME KEY=VALUE...      SmartFailing=true SmartUpdated=0
                             SmartCriticalWarning=spare,temperature
"""
import sys
import time

import dbus

ROOT = "/org/freedesktop/UDisks2"
MOCK = "org.freedesktop.DBus.Mock"
P = "org.freedesktop.UDisks2."
TYPES = {
    "SmartSupported": dbus.Boolean,
    "SmartEnabled": dbus.Boolean,
    "SmartUpdated": dbus.UInt64,
    "SmartFailing": dbus.Boolean,
    "SmartNumBadSectors": dbus.Int64,
}


def obj(path):
    return dbus.Interface(dbus.SystemBus().get_object("org.freedesktop.UDisks2", path), MOCK)


def path_of(name):
    return f"{ROOT}/drives/{name}"


def wait():
    for _ in range(100):
        try:
            dbus.SystemBus().get_object("org.freedesktop.UDisks2", ROOT).Ping(
                dbus_interface="org.freedesktop.DBus.Peer")
            return
        except dbus.DBusException:
            time.sleep(0.1)
    raise SystemExit("no stand-in UDisks2")


def add(path, iface, props):
    top = obj(ROOT)
    try:
        top.AddObject(path, iface, props, dbus.Array([], signature="(ssss)"))
    except dbus.DBusException:
        obj(path).AddProperties(iface, props)


def drive(name, model, gb, part, mount, kind):
    d = path_of(name)
    add(d, P + "Drive", {
        "Vendor": "", "Model": model, "Serial": "S" + name,
        "Size": dbus.UInt64(int(gb) * 10**9),
        "ConnectionBus": "usb" if kind == "none" else "",
        "Removable": dbus.Boolean(kind == "none"),
        "Ejectable": dbus.Boolean(False), "CanPowerOff": dbus.Boolean(False),
    })
    if kind == "ata":
        add(d, P + "Drive.Ata", {
            "SmartSupported": dbus.Boolean(True), "SmartEnabled": dbus.Boolean(True),
            "SmartUpdated": dbus.UInt64(int(time.time())), "SmartFailing": dbus.Boolean(False),
            "SmartNumBadSectors": dbus.Int64(8), "SmartTemperature": dbus.Double(307.15),
        })
    if kind == "nvme":
        add(d, P + "NVMe.Controller", {
            "SmartUpdated": dbus.UInt64(int(time.time())),
            "SmartCriticalWarning": dbus.Array([], signature="s"),
            "SmartTemperature": dbus.UInt16(314), "SmartSelftestStatus": "success",
        })
    points = [] if mount == "-" else [dbus.ByteArray(mount.encode() + b"\0")]
    block = f"{ROOT}/block_devices/{part}"
    add(block, P + "Block", {
        "Drive": dbus.ObjectPath(d), "CryptoBackingDevice": dbus.ObjectPath("/"),
        "IdLabel": "" if mount == "/" else name, "HintIgnore": dbus.Boolean(False),
        "Size": dbus.UInt64(int(gb) * 10**9),
    })
    add(block, P + "Filesystem", {"MountPoints": dbus.Array(points, signature="ay")})


def change(name, pairs):
    o = obj(path_of(name))
    bus = dbus.SystemBus().get_object("org.freedesktop.UDisks2", path_of(name))
    ifaces = [P + "Drive.Ata", P + "NVMe.Controller"]
    for iface in ifaces:
        try:
            bus.GetAll(iface, dbus_interface="org.freedesktop.DBus.Properties")
            break
        except dbus.DBusException:
            continue
    changed = {}
    for pair in pairs:
        key, value = pair.split("=", 1)
        if key == "SmartCriticalWarning":
            changed[key] = dbus.Array([w for w in value.split(",") if w], signature="s")
        elif TYPES[key] is dbus.Boolean:
            changed[key] = dbus.Boolean(value == "true")
        else:
            changed[key] = TYPES[key](int(value))
    o.UpdateProperties(iface, changed)


wait()
if sys.argv[1] == "drive":
    drive(*sys.argv[2:8])
else:
    change(sys.argv[2], sys.argv[3:])
