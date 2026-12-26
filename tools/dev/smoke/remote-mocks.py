#!/usr/bin/python3
"""Stand-ins on a private system bus for the remote desktop scenarios: polkit
(says no while the file named by argv[1] exists) and NetworkManager with one
active connection on the interface testnet0."""
import os
import sys

import dbus
import dbus.service
from dbus.mainloop.glib import DBusGMainLoop
from gi.repository import GLib

DBusGMainLoop(set_as_default=True)
NM = "org.freedesktop.NetworkManager"
UUID = "11111111-2222-3333-4444-555555555555"


class Polkit(dbus.service.Object):
    @dbus.service.method("org.freedesktop.PolicyKit1.Authority",
                         in_signature="(sa{sv})sa{ss}us", out_signature="(bba{ss})")
    def CheckAuthorization(self, subject, action, details, flags, cancel):
        print("asked", action, flush=True)
        return (not os.path.exists(sys.argv[1]), False, {})


class Thing(dbus.service.Object):
    def __init__(self, bus, path, properties):
        super().__init__(bus, path)
        self.properties = properties

    @dbus.service.method(dbus.PROPERTIES_IFACE, in_signature="s", out_signature="a{sv}")
    def GetAll(self, interface):
        return self.properties


bus = dbus.SystemBus()
names = [dbus.service.BusName("org.freedesktop.PolicyKit1", bus),
         dbus.service.BusName(NM, bus)]
things = [
    Polkit(bus, "/org/freedesktop/PolicyKit1/Authority"),
    Thing(bus, "/org/freedesktop/NetworkManager", {
        "ActiveConnections": dbus.Array([dbus.ObjectPath("/test/active")], signature="o")}),
    Thing(bus, "/test/active", {
        "Uuid": UUID, "State": dbus.UInt32(2), "Vpn": False,
        "Devices": dbus.Array([dbus.ObjectPath("/test/device")], signature="o")}),
    Thing(bus, "/test/device", {"IpInterface": "testnet0", "Interface": "testnet0"}),
]
print("ready", flush=True)
GLib.MainLoop().run()
