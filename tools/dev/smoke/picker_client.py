"""D-Bus test client calling org.freedesktop.portal.FileChooser through xdg-desktop-portal."""
import json
import sys
from gi.repository import Gio, GLib

NAME = "org.freedesktop.portal.Desktop"
PATH = "/org/freedesktop/portal/desktop"


def call_chooser(spec):
    bus = Gio.bus_get_sync(Gio.BusType.SESSION)
    me = bus.get_unique_name()[1:].replace(".", "_")
    loop = GLib.MainLoop()
    token = "picker1"
    answer = []

    def on_response(_c, _s, _p, _i, _n, params):
        answer.extend(params.unpack())
        loop.quit()

    sub = bus.signal_subscribe(
        NAME,
        "org.freedesktop.portal.Request",
        "Response",
        f"{PATH}/request/{me}/{token}",
        None,
        Gio.DBusSignalFlags.NONE,
        on_response,
    )
    opts = {"handle_token": GLib.Variant("s", token)}
    if spec.get("accept_label"):
        opts["accept_label"] = GLib.Variant("s", spec["accept_label"])
    if "multiple" in spec:
        opts["multiple"] = GLib.Variant("b", spec["multiple"])
    if "directory" in spec:
        opts["directory"] = GLib.Variant("b", spec["directory"])
    if "current_name" in spec:
        opts["current_name"] = GLib.Variant("s", spec["current_name"])
    if "current_folder" in spec:
        opts["current_folder"] = GLib.Variant(
            "ay", spec["current_folder"].encode("utf-8", "surrogateescape") + b"\x00"
        )
    if "files" in spec:
        opts["files"] = GLib.Variant(
            "aay",
            [f.encode("utf-8", "surrogateescape") + b"\x00" for f in spec["files"]],
        )
    if "filters" in spec:
        opts["filters"] = GLib.Variant("a(sa(us))", spec["filters"])
    if "current_filter" in spec:
        opts["current_filter"] = GLib.Variant("(sa(us))", spec["current_filter"])
    if "choices" in spec:
        opts["choices"] = GLib.Variant("a(ssa(ss)s)", spec["choices"])

    method = spec["method"]
    title = spec.get("title", "Choose")
    bus.call_sync(
        NAME,
        PATH,
        "org.freedesktop.portal.FileChooser",
        method,
        GLib.Variant("(ssa{sv})", ("", title, opts)),
        None,
        Gio.DBusCallFlags.NONE,
        -1,
    )
    loop.run()
    bus.signal_unsubscribe(sub)
    code, results = answer[0], answer[1]
    print(json.dumps({"code": code, "results": results}), flush=True)


if __name__ == "__main__":
    call_chooser(json.loads(sys.argv[1]))
