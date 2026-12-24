"""A fake UDisks2 for files-disks.sh: a USB stick and a locked disk. Nothing
of the host's: the private bus of the scenario."""
import sys
import time

import dbus

NAME = "org.freedesktop.UDisks2"
ROOT = "/org/freedesktop/UDisks2"
MOCK = "org.freedesktop.DBus.Mock"
P = "org.freedesktop.UDisks2."
STICK = ROOT + "/block_devices/sdb1"
LOCKED = ROOT + "/block_devices/sdc1"
CLEAR = ROOT + "/block_devices/dm_0"
USB = ROOT + "/drives/Stick"


def obj(path):
    return dbus.Interface(dbus.SystemBus().get_object(NAME, path), MOCK)


def points(*paths):
    return dbus.Array(
        [dbus.Array(list(p.encode() + b"\0"), signature="y") for p in paths], signature="ay"
    )


def block(label, size, drive, backing="/"):
    return {
        "IdLabel": label,
        "Size": dbus.UInt64(size),
        "HintIgnore": False,
        "Drive": dbus.ObjectPath(drive),
        "CryptoBackingDevice": dbus.ObjectPath(backing),
    }


def mount_method(at):
    code = (
        f"self.UpdateProperties('{P}Filesystem', {{'MountPoints': dbus.Array(["
        f"dbus.Array(list(b'{at}\\0'), signature='y')], signature='ay')}}); ret = '{at}'"
    )
    unmount = (
        f"self.UpdateProperties('{P}Filesystem', "
        "{'MountPoints': dbus.Array([], signature='ay')})"
    )
    return [("Mount", "a{sv}", "s", code), ("Unmount", "a{sv}", "", unmount)]


def setup(stick_at, secret_at):
    bus = dbus.SystemBus()
    for _ in range(200):
        if bus.name_has_owner(NAME):
            break
        time.sleep(0.05)
    root = obj(ROOT)
    root.AddObject(
        USB,
        P + "Drive",
        {"Removable": True, "Ejectable": True, "CanPowerOff": True, "ConnectionBus": "usb"},
        [("Eject", "a{sv}", "", ""), ("PowerOff", "a{sv}", "", "")],
    )
    root.AddObject(STICK, P + "Block", block("STICK", 16_000_000_000, USB), [])
    obj(STICK).AddProperties(P + "Filesystem", {"MountPoints": points()})
    obj(STICK).AddMethods(P + "Filesystem", mount_method(stick_at))
    root.AddObject(LOCKED, P + "Block", block("", 500_000_000_000, "/"), [])
    obj(LOCKED).AddProperties(P + "Encrypted", {"HintEncryptionType": "luks2"})
    unlock = (
        "assert args[0] == 'open sesame', 'bad passphrase'\n"
        f"objects['{ROOT}'].AddObject('{CLEAR}', '{P}Block', "
        f"{{'IdLabel': 'SECRET', 'Size': dbus.UInt64(500000000000), 'HintIgnore': False, "
        f"'Drive': dbus.ObjectPath('/'), 'CryptoBackingDevice': dbus.ObjectPath('{LOCKED}')}}, [])\n"
        f"objects['{CLEAR}'].AddProperties('{P}Filesystem', "
        "{'MountPoints': dbus.Array([], signature='ay')})\n"
        f"objects['{CLEAR}'].AddMethods('{P}Filesystem', {mount_method(secret_at)!r})\n"
        f"ret = '{CLEAR}'"
    )
    obj(LOCKED).AddMethods(P + "Encrypted", [("Unlock", "sa{sv}", "o", unlock)])


def calls(path, method):
    return sum(1 for c in obj(path).GetCalls() if str(c[1]) == method)


if sys.argv[1] == "setup":
    setup(sys.argv[2], sys.argv[3])
else:
    print(calls({"stick": STICK, "drive": USB, "locked": LOCKED}[sys.argv[2]], sys.argv[3]))
