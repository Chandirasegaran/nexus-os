"""Stand-ins for the cover: a music player and logind. Each records its calls."""
import os
import sys

import dbus
import dbus.mainloop.glib
import dbus.service
from gi.repository import GLib

log = open(sys.argv[2], "a", buffering=1)
PLAYER = "org.mpris.MediaPlayer2.Player"
PROPS = "org.freedesktop.DBus.Properties"
TITLE = "Evening\nRaga \u202e" + "long " * 40
ARTIST = "The Test Players"


class Player(dbus.service.Object):
    def __init__(self, bus, art):
        super().__init__(bus, "/org/mpris/MediaPlayer2")
        self.status = "Playing"
        self.art = art

    def all(self):
        meta = {"xesam:title": TITLE, "xesam:artist": dbus.Array([ARTIST], "s"), "mpris:artUrl": self.art}
        return {
            "PlaybackStatus": self.status,
            "Metadata": dbus.Dictionary(meta, "sv"),
            "CanGoNext": True,
            "CanGoPrevious": True,
            "CanPlay": True,
            "CanPause": True,
            "CanControl": True,
        }

    @dbus.service.method(PROPS, in_signature="s", out_signature="a{sv}")
    def GetAll(self, interface):
        if interface == PLAYER:
            return self.all()
        return {"Identity": "Test player"}

    @dbus.service.method(PROPS, in_signature="ss", out_signature="v")
    def Get(self, interface, name):
        return self.GetAll(interface)[name]

    @dbus.service.signal(PROPS, signature="sa{sv}as")
    def PropertiesChanged(self, interface, changed, invalid):
        pass

    @dbus.service.method(PLAYER)
    def PlayPause(self):
        log.write("PlayPause\n")
        self.status = "Paused" if self.status == "Playing" else "Playing"
        self.PropertiesChanged(PLAYER, {"PlaybackStatus": self.status}, [])

    @dbus.service.method(PLAYER)
    def Next(self):
        log.write("Next\n")

    @dbus.service.method(PLAYER)
    def Previous(self):
        log.write("Previous\n")

    @dbus.service.method(PLAYER)
    def Stop(self):
        log.write("Stop\n")


class Logind(dbus.service.Object):
    @dbus.service.method("org.freedesktop.login1.Manager", in_signature="b")
    def Suspend(self, ask):
        log.write("Suspend %d\n" % ask)

    @dbus.service.method("org.freedesktop.login1.Manager", in_signature="b")
    def Reboot(self, ask):
        log.write("Reboot %d\n" % ask)

    @dbus.service.method("org.freedesktop.login1.Manager", in_signature="b")
    def PowerOff(self, ask):
        log.write("PowerOff %d\n" % ask)


dbus.mainloop.glib.DBusGMainLoop(set_as_default=True)
if sys.argv[1] == "player":
    bus = dbus.SessionBus()
    name = dbus.service.BusName("org.mpris.MediaPlayer2.nxtest", bus)
    service = Player(bus, sys.argv[3])
else:
    bus = dbus.bus.BusConnection(os.environ["DBUS_SYSTEM_BUS_ADDRESS"])
    name = dbus.service.BusName("org.freedesktop.login1", bus)
    service = Logind(bus, "/org/freedesktop/login1")
print("ready", flush=True)
GLib.MainLoop().run()
