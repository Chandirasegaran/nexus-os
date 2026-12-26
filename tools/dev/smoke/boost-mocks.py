#!/usr/bin/env python3
"""Two connections with addresses on the fake NetworkManager, and what happens
to them, for boost.sh. Only the private bus of the test is touched."""
import sys

import dbus

NM = "org.freedesktop.NetworkManager"
MOCK = "org.freedesktop.DBus.Mock"
PROPS = "org.freedesktop.DBus.Properties"


def obj(path, interface, name=NM):
    return dbus.Interface(dbus.SystemBus().get_object(name, path, introspect=False), interface)


# NetworkManager's UUIDs of the three connections, for the choice.
UUID = {"ethernet": "aaaaaaaa-0000-0000-0000-000000000001",
        "wifi": "bbbbbbbb-0000-0000-0000-000000000002",
        "phone": "cccccccc-0000-0000-0000-000000000003"}


def devices():
    found = {}
    for path in obj("/org/freedesktop/NetworkManager", NM).GetDevices():
        props = obj(path, PROPS)
        kind = int(props.Get(NM + ".Device", "DeviceType"))
        name = str(props.Get(NM + ".Device", "Interface"))
        found["wifi" if kind == 2 else "phone" if name == "usb0" else "ethernet"] = str(path)
    return found


def device_set(path, **values):
    obj(path, MOCK).UpdateProperties(NM + ".Device", values, signature="sa{sv}")


def add(path, interface, **props):
    obj("/org/freedesktop/NetworkManager", MOCK).AddObject(
        path, interface, dbus.Dictionary(props, signature="sv"), dbus.Array([], signature="(ssss)"))


def have(path, interface, key, value):
    try:
        obj(path, MOCK).AddProperty(interface, key, value)
    except dbus.exceptions.DBusException:
        # UpdateProperties cannot carry an object path.
        obj(path, PROPS).Set(interface, key, value)


def line(path, what, name, number, title, driver="", metered=2):
    config = f"/org/freedesktop/NetworkManager/IP4Config/{number}"
    active = f"/org/freedesktop/NetworkManager/ActiveConnection/boost{number}"
    address = dbus.Array([dbus.Dictionary(
        {"address": f"192.168.{number}.50", "prefix": dbus.UInt32(24)}, signature="sv")],
        signature="a{sv}")
    add(config, NM + ".IP4Config", Gateway=f"192.168.{number}.1", AddressData=address)
    add(active, NM + ".Connection.Active", Id=title, Uuid=UUID[what], State=dbus.UInt32(2),
        Type="802-3-ethernet", Vpn=dbus.Boolean(False))
    for key, value in [("Ip4Config", dbus.ObjectPath(config)), ("Ip4Connectivity", dbus.UInt32(4)),
                       ("Metered", dbus.UInt32(metered)), ("IpInterface", name), ("Interface", name),
                       ("Driver", driver), ("ActiveConnection", dbus.ObjectPath(active))]:
        have(path, NM + ".Device", key, value)
    device_set(path, State=dbus.UInt32(100))


def main():
    what = sys.argv[1]
    found = devices()
    if what == "lines":
        obj("/org/freedesktop/NetworkManager", MOCK).AddMethod(NM, "CheckConnectivity", "", "u", "ret = 4")
        names = sys.argv[2:] or ["eth0", "lo"]
        line(found["ethernet"], "ethernet", names[0], 1, "Wired connection 1")
        line(found["wifi"], "wifi", names[1], 2, "Home")
    elif what == "phone":
        # A third one, on a cable, metered. Its name is no real interface here:
        # only the fake `ip` hears of it.
        obj("/org/freedesktop/NetworkManager", MOCK).AddEthernetDevice("usb0", "usb0", 100)
        line(devices()["phone"], "phone", "usb0", 3, "My phone", "rndis_host", 3)
    elif what == "set":  # set ethernet|wifi|phone PROPERTY NUMBER
        device_set(found[sys.argv[2]], **{sys.argv[3]: dbus.UInt32(int(sys.argv[4]))})
    elif what == "sleep":
        logind = obj("/org/freedesktop/login1", MOCK, "org.freedesktop.login1")
        logind.EmitSignal("org.freedesktop.login1.Manager", "PrepareForSleep", "b",
                          dbus.Array([dbus.Boolean(True)], signature="v"))
    elif what == "polkit":  # polkit yes|no
        polkit = obj("/org/freedesktop/PolicyKit1/Authority", MOCK, "org.freedesktop.PolicyKit1")
        allowed = ["org.nexusos.system.boost"] if sys.argv[2] == "yes" else []
        polkit.SetAllowed(dbus.Array(allowed, signature="s"))


main()
