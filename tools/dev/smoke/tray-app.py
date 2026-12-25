"""A pretend program with a tray icon: tray-app.py KIND NAME COLOUR LOG
Writes every call it gets to LOG. Kinds: pixels, name, theme, menuonly, nomenu,
attention, busy (100 icons a second), mute (its menu never answers), huge."""
import os
import struct
import sys
import zlib

import dbus
import dbus.mainloop.glib
import dbus.service
from gi.repository import GLib

kind, name, colour, log = sys.argv[1:5]
ITEM = "org.kde.StatusNotifierItem"
MENU = "com.canonical.dbusmenu"
PROPS = "org.freedesktop.DBus.Properties"
RGB = bytes.fromhex(colour)


def say(words):
    with open(log, "a") as f:
        f.write(f"{name}: {words}\n")


def pixels(size, rgb=RGB):
    return dbus.Struct((size, size, dbus.ByteArray((b"\xff" + rgb) * (size * size))), signature="iiay")


def png(path, size=48):
    raw = b"".join(b"\0" + (RGB + b"\xff") * size for _ in range(size))
    part = lambda t, d: struct.pack(">I", len(d)) + t + d + struct.pack(">I", zlib.crc32(t + d))
    with open(path, "wb") as f:
        f.write(b"\x89PNG\r\n\x1a\n" + part(b"IHDR", struct.pack(">IIBBBBB", size, size, 8, 6, 0, 0, 0))
                + part(b"IDAT", zlib.compress(raw)) + part(b"IEND", b""))


def props():
    huge = kind == "huge"
    p = {
        "Id": name, "Title": "W" * 100_000 if huge else name.capitalize(),
        "Category": "ApplicationStatus", "Status": "Active", "IconName": "",
        "ItemIsMenu": dbus.Boolean(kind == "menuonly"),
        "IconPixmap": dbus.Array([pixels(1024 if huge else 32)], signature="(iiay)"),
    }
    if kind != "nomenu":
        p["Menu"] = dbus.ObjectPath("/Menu")
    if kind == "name":
        p["IconName"] = "foot"
        p["IconPixmap"] = dbus.Array([], signature="(iiay)")
    if kind == "theme":
        folder = os.path.join(os.path.dirname(log), "icons-" + name)
        os.makedirs(folder, exist_ok=True)
        png(os.path.join(folder, name + "-sign.png"))
        p.update(IconThemePath=folder, IconName=name + "-sign",
                 IconPixmap=dbus.Array([], signature="(iiay)"))
    if kind == "attention":
        p["Status"] = "NeedsAttention"
    return p


def line(i, children=(), **more):
    more = {k.replace("_", "-"): v for k, v in more.items()}
    return dbus.Struct((dbus.Int32(i), dbus.Dictionary(more, signature="sv"),
                        dbus.Array(children, signature="v")), signature="ia{sv}av")


def menu():
    if kind == "huge":
        return line(0, [line(i, label="L" * 5000) for i in range(1, 2000)])
    inner = [line(21, label="Online", toggle_type="radio", toggle_state=1),
             line(22, label="Away", toggle_type="radio", toggle_state=0)]
    return line(0, [
        line(1, label="_Open " + name.capitalize(),
             shortcut=dbus.Array([dbus.Array(["Control", "O"], signature="s")], signature="as")),
        line(2, inner, label="Status", children_display="submenu"),
        line(3, label="Notifications", toggle_type="checkmark", toggle_state=1),
        line(4, label="Not now", enabled=dbus.Boolean(False)),
        line(5, type="separator"),
        line(6, label="Quit"),
    ])


class Item(dbus.service.Object):
    now = props()

    @dbus.service.method(PROPS, in_signature="ss", out_signature="v")
    def Get(self, _, key):
        return self.now[key]

    @dbus.service.method(PROPS, in_signature="s", out_signature="a{sv}")
    def GetAll(self, _):
        return self.now

    @dbus.service.method(ITEM, in_signature="ii")
    def Activate(self, x, y):
        say("activate")

    @dbus.service.method(ITEM, in_signature="ii")
    def SecondaryActivate(self, x, y):
        say("middle")

    @dbus.service.method(ITEM, in_signature="ii")
    def ContextMenu(self, x, y):
        say("context")

    @dbus.service.method(ITEM, in_signature="is")
    def Scroll(self, delta, way):
        say(f"scroll {delta} {way}")

    @dbus.service.method(ITEM, in_signature="s")
    def ProvideXdgActivationToken(self, token):
        say("token" if token else "empty token")

    @dbus.service.signal(ITEM)
    def NewIcon(self):
        pass


class Menu(dbus.service.Object):
    @dbus.service.method(MENU, in_signature="iias", out_signature="u(ia{sv}av)", async_callbacks=("ok", "bad"))
    def GetLayout(self, parent, depth, names, ok, bad):
        if kind != "mute":
            ok(dbus.UInt32(1), menu())

    @dbus.service.method(MENU, in_signature="i", out_signature="b")
    def AboutToShow(self, i):
        return False

    @dbus.service.method(MENU, in_signature="isvu")
    def Event(self, i, what, data, time):
        if what == "clicked":
            say(f"clicked {i}")
            if i == 6:
                GLib.timeout_add(50, loop.quit)

    @dbus.service.method(PROPS, in_signature="s", out_signature="a{sv}")
    def GetAll(self, _):
        return {"Version": dbus.UInt32(3), "Status": "normal"}


dbus.mainloop.glib.DBusGMainLoop(set_as_default=True)
bus = dbus.SessionBus()
item = Item(bus, "/StatusNotifierItem")
lines = Menu(bus, "/Menu")
loop = GLib.MainLoop()


def register(*_):
    try:
        w = bus.get_object("org.kde.StatusNotifierWatcher", "/StatusNotifierWatcher")
        there = w.Get("org.kde.StatusNotifierWatcher", "IsStatusNotifierHostRegistered", dbus_interface=PROPS)
        say(f"tray {bool(there)}".lower())
        # Both spellings.
        at = "/StatusNotifierItem" if kind == "pixels" else bus.get_unique_name()
        w.RegisterStatusNotifierItem(at, dbus_interface="org.kde.StatusNotifierWatcher")
    except dbus.DBusException as err:
        say(f"no tray: {err.get_dbus_name()}")


register()
bus.add_signal_receiver(lambda n, old, new: new and register(), "NameOwnerChanged",
                        "org.freedesktop.DBus", arg0="org.kde.StatusNotifierWatcher")
if kind == "busy":
    step = [0]

    def change():
        step[0] += 1
        item.now["IconPixmap"] = dbus.Array([pixels(32, bytes((step[0] % 256, 90, 90)))], signature="(iiay)")
        item.NewIcon()
        return True

    GLib.timeout_add(10, change)
loop.run()
