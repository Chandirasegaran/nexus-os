"""Stand-in for GeoClue on the private "system" bus.

start: offer the Manager. ask APP: ask our agent whether APP may, as GeoClue
does, and print the answer. use 1|0: the location is, or is no longer, in use.
"""
import sys
import dbus

bus = dbus.SystemBus()
NAME = "org.freedesktop.GeoClue2"
PATH = "/org/freedesktop/GeoClue2/Manager"
MANAGER = "org.freedesktop.GeoClue2.Manager"
MOCK = "org.freedesktop.DBus.Mock"
manager = bus.get_object(NAME, PATH, introspect=False)

if sys.argv[1] == "start":
    manager.AddMethod(MANAGER, "AddAgent", "s", "", "", dbus_interface=MOCK)
    manager.AddProperty(MANAGER, "InUse", dbus.Boolean(False), dbus_interface=MOCK)
elif sys.argv[1] == "ask":
    for name in bus.list_names():
        # Never call ourselves: nothing would answer.
        if not name.startswith(":") or name == bus.get_unique_name():
            continue
        agent = bus.get_object(name, "/org/freedesktop/GeoClue2/Agent", introspect=False)
        try:
            about = agent.Introspect(dbus_interface="org.freedesktop.DBus.Introspectable",
                                     timeout=1)
            if "GeoClue2.Agent" not in about:
                continue
            yes, level = agent.AuthorizeApp(sys.argv[2], dbus.UInt32(8), signature="su",
                                            dbus_interface="org.freedesktop.GeoClue2.Agent",
                                            timeout=30)
        except dbus.DBusException:
            continue
        print("allowed" if yes else "refused", flush=True)
        break
else:
    manager.UpdateProperties(MANAGER, {"InUse": dbus.Boolean(sys.argv[2] == "1")},
                             signature="sa{sv}", dbus_interface=MOCK)
