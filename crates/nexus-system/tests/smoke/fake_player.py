"""A small MPRIS player on the session bus: python3 fake_player.py NAME TITLE ART_URL"""
import sys

import dbus
import dbus.mainloop.glib
import dbus.service
from gi.repository import GLib

ROOT = "org.mpris.MediaPlayer2"
PLAYER = "org.mpris.MediaPlayer2.Player"
PROPS = "org.freedesktop.DBus.Properties"


class Player(dbus.service.Object):
    def __init__(self, bus, title, art):
        super().__init__(bus, "/org/mpris/MediaPlayer2")
        self.values = {
            ROOT: {"Identity": title + " player", "DesktopEntry": "fake"},
            PLAYER: {
                "PlaybackStatus": "Paused",
                "Metadata": dbus.Dictionary(
                    {
                        "mpris:trackid": dbus.ObjectPath("/track/1"),
                        "mpris:length": dbus.Int64(200_000_000),
                        "mpris:artUrl": art,
                        "xesam:title": title,
                        "xesam:artist": dbus.Array(["A", "B"], signature="s"),
                        "xesam:album": "Album",
                    },
                    signature="sv",
                ),
                "Position": dbus.Int64(1_000_000),
                "Rate": 1.0,
                "Shuffle": False,
                "LoopStatus": "None",
                "CanGoNext": True,
                "CanGoPrevious": True,
                "CanSeek": True,
            },
        }

    def change(self, key, value):
        self.values[PLAYER][key] = value
        self.PropertiesChanged(PLAYER, {key: value}, [])

    @dbus.service.method(PROPS, "s", "a{sv}")
    def GetAll(self, interface):
        return dbus.Dictionary(self.values[interface], signature="sv")

    @dbus.service.method(PROPS, "ssv")
    def Set(self, interface, key, value):
        self.change(key, value)

    @dbus.service.signal(PROPS, "sa{sv}as")
    def PropertiesChanged(self, interface, changed, invalidated):
        pass

    @dbus.service.method(PLAYER)
    def PlayPause(self):
        playing = self.values[PLAYER]["PlaybackStatus"] == "Playing"
        self.change("PlaybackStatus", "Paused" if playing else "Playing")

    @dbus.service.method(PLAYER)
    def Next(self):
        meta = dbus.Dictionary(self.values[PLAYER]["Metadata"], signature="sv")
        meta["xesam:title"] = "Next song"
        self.change("Metadata", meta)

    @dbus.service.method(PLAYER, "ox")
    def SetPosition(self, track, position):
        self.values[PLAYER]["Position"] = dbus.Int64(position)
        self.Seeked(position)

    @dbus.service.signal(PLAYER, "x")
    def Seeked(self, position):
        pass


dbus.mainloop.glib.DBusGMainLoop(set_as_default=True)
bus = dbus.SessionBus()
name = dbus.service.BusName(ROOT + "." + sys.argv[1], bus)
player = Player(bus, sys.argv[2], sys.argv[3])
GLib.MainLoop().run()
