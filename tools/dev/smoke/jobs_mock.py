# Stand-ins for apps-jobs.sh: "polkit" says yes on the private system bus;
# "notes" records each notification, one line, into the file given.
import sys
import dbus, dbus.service
from dbus.mainloop.glib import DBusGMainLoop
from gi.repository import GLib

DBusGMainLoop(set_as_default=True)


class Polkit(dbus.service.Object):
    @dbus.service.method("org.freedesktop.PolicyKit1.Authority",
                         in_signature="(sa{sv})sa{ss}us", out_signature="(bba{ss})")
    def CheckAuthorization(self, subject, action, details, flags, cancellation):
        return (True, False, dbus.Dictionary({}, signature="ss"))


class Notes(dbus.service.Object):
    last = 0

    @dbus.service.method("org.freedesktop.Notifications",
                         in_signature="susssasa{sv}i", out_signature="u")
    def Notify(self, app, replaces, icon, summary, body, actions, hints, expire):
        Notes.last += 1
        with open(sys.argv[2], "a") as out:
            out.write(f"{summary}|{body}\n")
        return Notes.last


if sys.argv[1] == "polkit":
    bus = dbus.SystemBus()
    name = dbus.service.BusName("org.freedesktop.PolicyKit1", bus)
    Polkit(bus, "/org/freedesktop/PolicyKit1/Authority")
else:
    bus = dbus.SessionBus()
    name = dbus.service.BusName("org.freedesktop.Notifications", bus)
    Notes(bus, "/org/freedesktop/Notifications")
print("ready", flush=True)
GLib.MainLoop().run()
