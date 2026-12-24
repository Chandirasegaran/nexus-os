"""A program that prints through the desktop portal the way GTK and Firefox do.

prepared FILE: PreparePrint, then Print with the token and the file.
direct FILE: Print without preparing.
"""
import os, sys
from gi.repository import Gio, GLib

bus = Gio.bus_get_sync(Gio.BusType.SESSION)
NAME = "org.freedesktop.portal.Desktop"
PATH = "/org/freedesktop/portal/desktop"
me = bus.get_unique_name()[1:].replace(".", "_")
loop = GLib.MainLoop()
count = 0


def say(*words):
    print(*words, flush=True)


def request(method, signature, args, options, fd=None):
    global count
    count += 1
    token = f"p{count}"
    options = dict(options, handle_token=GLib.Variant("s", token))
    answer = []

    def response(_c, _s, _p, _i, _n, params):
        answer.extend(params.unpack())
        loop.quit()

    sub = bus.signal_subscribe(NAME, "org.freedesktop.portal.Request", "Response",
                               f"{PATH}/request/{me}/{token}", None,
                               Gio.DBusSignalFlags.NONE, response)
    fds = None
    if fd is not None:
        fds = Gio.UnixFDList.new()
        args = (*args, fds.append(fd))
    bus.call_with_unix_fd_list_sync(
        NAME, PATH, "org.freedesktop.portal.Print", method,
        GLib.Variant(signature, (*args, options)), None,
        Gio.DBusCallFlags.NONE, -1, fds, None)
    loop.run()
    bus.signal_unsubscribe(sub)
    return answer


title = "A report.pdf"
extra = {}
if sys.argv[1] == "prepared":
    settings = {"n-copies": GLib.Variant("s", "1")}
    code, result = request("PreparePrint", "(ssa{sv}a{sv}a{sv})",
                           ("", title, settings, {}), {})
    say("prepared", code)
    if code != 0:
        sys.exit(0)
    for key, value in sorted(result["settings"].items()):
        say("setting", key, value)
    say("width", result["page-setup"]["Width"])
    extra["token"] = GLib.Variant("u", result["token"])
fd = os.open(sys.argv[2], os.O_RDONLY)
code, _ = request("Print", "(ssha{sv})", ("", title), extra, fd)
say("printed", code)
