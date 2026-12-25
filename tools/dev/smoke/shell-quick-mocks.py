"""Set up the fake services shell-quick.sh runs against, and poke them.
Uses the mocks of crates/nexus-system's tests; nothing of the host's."""
import subprocess
import sys
import time

import dbus

NM = "org.freedesktop.NetworkManager"
MOCK = "org.freedesktop.DBus.Mock"
BUDS = "/org/bluez/hci0/dev_AA_BB_CC_00_11_22"
UP = "org.freedesktop.UPower"


def bus():
    return dbus.SystemBus()


def wait_name(name):
    b = bus()
    for _ in range(200):
        if b.name_has_owner(name):
            return b
        time.sleep(0.05)
    raise SystemExit(f"{name} did not appear")


def obj(name, path, interface=MOCK):
    return dbus.Interface(bus().get_object(name, path), interface)


def device(path):
    return obj(NM, path)


def network():
    wait_name(NM)
    manager = obj(NM, "/org/freedesktop/NetworkManager")
    wifi = manager.AddWiFiDevice("wlan0", "wlan0", 30)
    manager.AddEthernetDevice("eth0", "eth0", 20)
    manager.AddAccessPoint(wifi, "a1", "Home", "00:11:22:33:44:01", 2, 5180, 54000, 80, 0x100)
    manager.AddAccessPoint(wifi, "a2", "Cafe", "00:11:22:33:44:02", 2, 2412, 54000, 45, 0)
    manager.AddProperty(NM, "ConnectivityCheckEnabled", True)
    manager.UpdateProperties(NM, {"Connectivity": dbus.UInt32(4)})
    # Like NetworkManager, take the request and then get on with it.
    manager.AddMethod(
        NM, "AddAndActivateConnection", "a{sa{sv}}oo", "oo",
        "ret = ('/org/freedesktop/NetworkManager/Settings/77', '/org/freedesktop/NetworkManager/ActiveConnection/77')",
    )
    device(wifi).AddMethod(NM + ".Device", "Disconnect", "", "", "")
    settings = obj(NM, "/org/freedesktop/NetworkManager/Settings", NM + ".Settings")
    settings.AddConnection(dbus.Dictionary({
        "connection": dbus.Dictionary({
            "id": "Office VPN", "type": "vpn", "uuid": "0b4c7c9e-5b51-4d55-9a0d-1f2e3d4c5b6a"}, signature="sv"),
        "vpn": dbus.Dictionary(
            {"service-type": "org.freedesktop.NetworkManager.openvpn"}, signature="sv"),
    }, signature="sa{sv}"))


def wifi_path():
    for path in obj(NM, "/org/freedesktop/NetworkManager", NM).GetDevices():
        if "wlan0" in str(path):
            return path
    raise SystemExit("no wlan0")


def bluetooth():
    wait_name("org.bluez")
    root = bus().get_object("org.bluez", "/")
    dbus.Interface(root, "org.bluez.Mock").AddAdapter("hci0", "pc")
    bluez = dbus.Interface(root, "org.bluez.Mock")
    # The mock's StartDiscovery reads a filter that nothing has set yet.
    obj("org.bluez", "/org/bluez/hci0").AddProperty(
        "org.bluez.Adapter1", "DiscoveryFilter", dbus.Dictionary({}, signature="sv"))
    bluez.AddDevice("hci0", "AA:BB:CC:00:11:22", "Buds")
    bluez.PairDevice("hci0", "AA:BB:CC:00:11:22")
    buds = obj("org.bluez", BUDS)
    buds.UpdateProperties("org.bluez.Device1", {
        "Name": "Buds", "Icon": "audio-headset", "Paired": True, "Connected": True})
    buds.AddProperty("org.bluez.Battery1", "Percentage", dbus.Byte(70))
    buds.UpdateProperties("org.bluez.Battery1", {"Percentage": dbus.Byte(70)})
    buds.AddMethod("org.bluez.Device1", "Disconnect", "", "",
                   "self.UpdateProperties('org.bluez.Device1', {'Connected': dbus.Boolean(False)})")


def power():
    wait_name(UP)
    up = obj(UP, "/org/freedesktop/UPower")
    up.AddDischargingBattery("BAT0", "Main", 55.0, 3600)
    up.SetupDisplayDevice(2, 2, 55.0, 27.5, 50.0, 10.0, 3600, 0, True, "battery-good", 1)
    up.UpdateProperties(UP, {"OnBattery": False})
    up.UpdateProperties(UP, {"OnBattery": True})
    wait_name("org.freedesktop.login1")
    session = obj("org.freedesktop.login1", "/org/freedesktop/login1")
    session.AddObject("/org/freedesktop/login1/session/auto", "org.freedesktop.login1.Session",
                      {}, [("SetBrightness", "ssu", "", "")])


def main():
    what = sys.argv[1]
    if what == "setup":
        network()
        bluetooth()
        power()
    elif what == "network":
        network()
    elif what == "bluetooth":
        bluetooth()
    elif what == "newcomer":
        # A stronger network comes up while the list is open.
        obj(NM, "/org/freedesktop/NetworkManager").AddAccessPoint(
            wifi_path(), "a3", "Attic", "00:11:22:33:44:03", 2, 2412, 54000, 99, 0x100)
    elif what == "wrong-password":
        device(wifi_path()).EmitSignal(
            NM + ".Device", "StateChanged", "uuu", [dbus.UInt32(60), dbus.UInt32(50), dbus.UInt32(8)])
    elif what == "wifi-state":
        device(wifi_path()).UpdateProperties(NM + ".Device", {"State": dbus.UInt32(int(sys.argv[2]))})
    elif what == "join":
        # The access point in use: NetworkManager's word for "connected".
        path = wifi_path()
        dev = device(path)
        aps = obj(NM, path, NM + ".Device.Wireless").GetAccessPoints()
        home = next(a for a in aps if str(a).endswith("a1"))
        dev.AddProperty(NM + ".Device.Wireless", "ActiveAccessPoint", dbus.ObjectPath(home))
        dev.UpdateProperties(NM + ".Device", {"State": dbus.UInt32(100)})
    elif what == "calls":
        for call in device(wifi_path()).GetCalls():
            print(call[1])
        for call in obj(NM, "/org/freedesktop/NetworkManager").GetCalls():
            print(call[1], call[2])
    elif what == "brightness":
        auto = obj("org.freedesktop.login1", "/org/freedesktop/login1/session/auto")
        for call in auto.GetCalls():
            if call[1] == "SetBrightness":
                print(int(call[2][2]))
    elif what in ("plug", "unplug"):
        # The charger goes in or comes out.
        plugged = what == "plug"
        display = obj(UP, "/org/freedesktop/UPower/devices/DisplayDevice", UP + ".Device")
        display.Set(UP + ".Device", "State", dbus.UInt32(1 if plugged else 2),
                    dbus_interface="org.freedesktop.DBus.Properties")
        obj(UP, "/org/freedesktop/UPower").SetDeviceProperties(
            "/org/freedesktop/UPower/devices/DisplayDevice",
            {"State": dbus.UInt32(1 if plugged else 2),
             "TimeToFull": dbus.Int64(2880 if plugged else 0),
             "TimeToEmpty": dbus.Int64(0 if plugged else 11400)})
        obj(UP, "/org/freedesktop/UPower").UpdateProperties(UP, {"OnBattery": not plugged})
    elif what == "hold":
        # Plugged in and staying at the limit.
        obj(UP, "/org/freedesktop/UPower").SetDeviceProperties(
            "/org/freedesktop/UPower/devices/DisplayDevice", {"State": dbus.UInt32(5)})
        obj(UP, "/org/freedesktop/UPower").UpdateProperties(UP, {"OnBattery": False})
    elif what == "percent":
        obj(UP, "/org/freedesktop/UPower").SetDeviceProperties(
            "/org/freedesktop/UPower/devices/DisplayDevice",
            {"Percentage": dbus.Double(float(sys.argv[2]))})
    elif what == "buds":
        # buds LEVEL|unknown|gone [ICON]
        buds = obj("org.bluez", BUDS)
        level = sys.argv[2]
        changed = {"Connected": dbus.Boolean(level != "gone")}
        if len(sys.argv) > 3:
            changed["Icon"] = sys.argv[3]
        if level.isdigit():
            buds.UpdateProperties("org.bluez.Battery1", {"Percentage": dbus.Byte(int(level))})
        elif level == "unknown":
            # The same headphones again, without a word about their battery.
            obj("org.bluez", "/org/bluez/hci0", "org.bluez.Adapter1").RemoveDevice(
                dbus.ObjectPath(BUDS))
            bluez = dbus.Interface(bus().get_object("org.bluez", "/"), "org.bluez.Mock")
            bluez.AddDevice("hci0", "AA:BB:CC:00:11:22", "Buds")
            bluez.PairDevice("hci0", "AA:BB:CC:00:11:22")
            buds = obj("org.bluez", BUDS)
            changed.update({"Name": "Buds", "Paired": True})
            changed.setdefault("Icon", "audio-headset")
        buds.UpdateProperties("org.bluez.Device1", changed)
    elif what == "bluetooth-level":
        # Headphones that begin to tell their level.
        obj("org.bluez", BUDS).AddProperty(
            "org.bluez.Battery1", "Percentage", dbus.Byte(int(sys.argv[2])))
        obj("org.bluez", BUDS).UpdateProperties(
            "org.bluez.Battery1", {"Percentage": dbus.Byte(int(sys.argv[2]))})
    elif what == "usb-headset":
        # A headset with its own receiver: only UPower knows it, and says it charges.
        obj(UP, "/org/freedesktop/UPower").AddObject(
            "/org/freedesktop/UPower/devices/headset_dev_1", UP + ".Device",
            {"Type": dbus.UInt32(17), "PowerSupply": False, "IsPresent": True,
             "NativePath": "hidpp_battery_1", "Model": "USB headset", "Serial": "1",
             "State": dbus.UInt32(1), "BatteryLevel": dbus.UInt32(1),
             "Percentage": dbus.Double(float(sys.argv[2]))}, [])
        obj(UP, "/org/freedesktop/UPower").EmitSignal(
            UP, "DeviceAdded", "o",
            [dbus.ObjectPath("/org/freedesktop/UPower/devices/headset_dev_1")])
    elif what == "pair-question":
        b = bus()
        for name in b.list_names():
            if not name.startswith(":"):
                continue
            try:
                agent = dbus.Interface(
                    b.get_object(name, "/org/nexus/system/agent", introspect=False), "org.bluez.Agent1")
                agent.get_dbus_method("Cancel")(timeout=1)
            except dbus.exceptions.DBusException:
                continue
            subprocess.run([
                "dbus-send", "--system", "--print-reply", "--reply-timeout=60000", f"--dest={name}",
                "/org/nexus/system/agent", "org.bluez.Agent1.RequestConfirmation",
                f"objpath:{BUDS}", "uint32:123456"], check=False)
            return
        raise SystemExit("no pairing agent")


main()
