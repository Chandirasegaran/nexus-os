"""The services of the system Settings speaks to beyond those of
shell-quick-mocks.py. Fakes on the private bus; nothing of the host's."""
import sys
import time

import dbus

MOCK = "org.freedesktop.DBus.Mock"


def obj(bus, name, path, interface=MOCK):
    return dbus.Interface(bus.get_object(name, path), interface)


def wait(bus, name):
    for _ in range(200):
        if bus.name_has_owner(name):
            return
        time.sleep(0.05)
    raise SystemExit(f"{name} did not appear")


def setup():
    bus = dbus.SystemBus()
    name = "org.freedesktop.timedate1"
    wait(bus, name)
    t = obj(bus, name, "/org/freedesktop/timedate1")
    t.AddProperties(name, {"Timezone": "Asia/Kolkata", "NTP": True, "CanNTP": True})
    t.AddMethods(name, [
        ("ListTimezones", "", "as", "ret = ['Asia/Kolkata', 'Europe/London', 'UTC']"),
        ("SetTimezone", "sb", "",
         f"self.UpdateProperties('{name}', {{'Timezone': args[0]}})"),
        ("SetNTP", "bb", "", f"self.UpdateProperties('{name}', {{'NTP': args[0]}})"),
    ])
    name = "org.freedesktop.locale1"
    wait(bus, name)
    loc = obj(bus, name, "/org/freedesktop/locale1")
    loc.AddProperties(name, {"Locale": dbus.Array(["LANG=en_IN.UTF-8"], signature="s")})
    loc.AddMethod(name, "SetLocale", "asb", "",
                  f"self.UpdateProperties('{name}', {{'Locale': args[0]}})")
    name = "org.freedesktop.hostname1"
    wait(bus, name)
    host = obj(bus, name, "/org/freedesktop/hostname1")
    host.AddProperties(name, {"Hostname": "nexus"})
    # A rename that the user does not give a password for.
    host.AddMethod(
        name, "SetStaticHostname", "sb", "",
        "if args[0] == 'refused':\n"
        "    raise dbus.exceptions.DBusException('no', name='org.freedesktop.PolicyKit1.Error.NotAuthorized')\n"
        f"self.UpdateProperties('{name}', {{'Hostname': args[0]}})")
    accounts()
    name = "org.freedesktop.impl.portal.PermissionStore"
    session = dbus.SessionBus()
    wait(session, name)
    store = obj(session, name, "/org/freedesktop/impl/portal/PermissionStore")
    store.AddMethods(name, [
        ("Lookup", "ss", "a{sas}v",
         "table = self.__dict__.setdefault('held', {'camera': {'org.example.Cheese': ['yes']}})\n"
         "apps = table.get(args[1], {})\n"
         "ret = (dbus.Dictionary(apps, signature='sas'), dbus.String('', variant_level=1))"),
        ("SetPermission", "sbssas", "",
         "table = self.__dict__.setdefault('held', {'camera': {'org.example.Cheese': ['yes']}})\n"
         "table.setdefault(args[2], {})[str(args[3])] = [str(w) for w in args[4]]"),
    ])


def accounts():
    """AccountsService with the one user of this container, and what upower
    recorded of the battery, for the page's picture of the day."""
    bus = dbus.SystemBus()
    name = "org.freedesktop.Accounts"
    wait(bus, name)
    user = "/org/freedesktop/Accounts/User0"
    manager = obj(bus, name, "/org/freedesktop/Accounts")
    manager.AddObject(user, name + ".User", {"RealName": "Test Person", "IconFile": ""}, [
        ("SetRealName", "s", "",
         f"self.UpdateProperties('{name}.User', {{'RealName': args[0]}})"),
    ])
    manager.AddMethod(name, "FindUserByName", "s", "o", f"ret = dbus.ObjectPath('{user}')")
    wait(bus, "org.freedesktop.UPower")
    battery = obj(bus, "org.freedesktop.UPower", "/org/freedesktop/UPower/devices/BAT0")
    battery.AddMethod(
        "org.freedesktop.UPower.Device", "GetHistory", "suu", "a(udu)",
        # A day with a night nothing is known of: down, then charging.
        "import time\n"
        "now = int(time.time())\n"
        "ret = [(now - h * 3600, 40.0 + h * 2.5, 2) for h in range(23, 15, -1)] + "
        "[(now - h * 1800, 80.0 - h * 4.0, 1) for h in range(8, -1, -1)]")


def call(what):
    bus = dbus.SystemBus()
    names = {
        "zone": ("org.freedesktop.timedate1", "/org/freedesktop/timedate1", "Timezone"),
        "host": ("org.freedesktop.hostname1", "/org/freedesktop/hostname1", "Hostname"),
    }
    name, path, prop = names[what]
    print(obj(bus, name, path, "org.freedesktop.DBus.Properties").Get(name, prop))


if sys.argv[1] == "setup":
    setup()
else:
    call(sys.argv[1])
