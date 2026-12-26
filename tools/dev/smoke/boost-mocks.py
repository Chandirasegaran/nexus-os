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


def devices():
    # "lo" stands in for the Wi-Fi card: the helper wants interfaces that exist.
    found = {}
    for path in obj("/org/freedesktop/NetworkManager", NM).GetDevices():
        kind = obj(path, PROPS).Get(NM + ".Device", "DeviceType")
        found[int(kind)] = str(path)
    return found[1], found[2]


def device_set(path, **values):
    obj(path, MOCK).UpdateProperties(NM + ".Device", values, signature="sa{sv}")


def line(path, name, number):
    config = f"/org/freedesktop/NetworkManager/IP4Config/{number}"
    address = dbus.Array([dbus.Dictionary(
        {"address": f"192.168.{number}.50", "prefix": dbus.UInt32(24)}, signature="sv")],
        signature="a{sv}")
    obj("/org/freedesktop/NetworkManager", MOCK).AddObject(
        config, NM + ".IP4Config",
        dbus.Dictionary({"Gateway": f"192.168.{number}.1", "AddressData": address}, signature="sv"),
        dbus.Array([], signature="(ssss)"))
    mock = obj(path, MOCK)
    for key, value in [("Ip4Config", dbus.ObjectPath(config)), ("Ip4Connectivity", dbus.UInt32(4)),
                       ("Metered", dbus.UInt32(2)), ("IpInterface", name), ("Interface", name)]:
        try:
            mock.AddProperty(NM + ".Device", key, value)
        except dbus.exceptions.DBusException:
            device_set(path, **{key: value})
    device_set(path, State=dbus.UInt32(100))


def main():
    what = sys.argv[1]
    ethernet, wifi = devices()
    if what == "lines":
        obj("/org/freedesktop/NetworkManager", MOCK).AddMethod(NM, "CheckConnectivity", "", "u", "ret = 4")
        names = sys.argv[2:] or ["eth0", "lo"]
        line(ethernet, names[0], 1)
        line(wifi, names[1], 2)
    elif what == "set":  # set ethernet|wifi PROPERTY NUMBER
        path = ethernet if sys.argv[2] == "ethernet" else wifi
        device_set(path, **{sys.argv[3]: dbus.UInt32(int(sys.argv[4]))})
    elif what == "sleep":
        logind = obj("/org/freedesktop/login1", MOCK, "org.freedesktop.login1")
        logind.EmitSignal("org.freedesktop.login1.Manager", "PrepareForSleep", "b",
                          dbus.Array([dbus.Boolean(True)], signature="v"))
    elif what == "polkit":  # polkit yes|no
        polkit = obj("/org/freedesktop/PolicyKit1/Authority", MOCK, "org.freedesktop.PolicyKit1")
        allowed = ["org.nexusos.system.boost"] if sys.argv[2] == "yes" else []
        polkit.SetAllowed(dbus.Array(allowed, signature="s"))


main()
