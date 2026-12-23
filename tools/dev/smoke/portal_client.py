"""A program that uses the desktop portal the way Firefox does.

share TYPES PERSIST [TOKEN]: ask to share, then read commands from a fifo.
shot INTERACTIVE: take a screenshot.
"""
import os, subprocess, sys
from gi.repository import Gio, GLib

bus = Gio.bus_get_sync(Gio.BusType.SESSION)
NAME = "org.freedesktop.portal.Desktop"
PATH = "/org/freedesktop/portal/desktop"
me = bus.get_unique_name()[1:].replace(".", "_")
loop = GLib.MainLoop()
count = 0


def say(*words):
    print(*words, flush=True)


def request(interface, method, signature, args, options):
    """Call a portal method and wait for its Response."""
    global count
    count += 1
    token = f"t{count}"
    options = dict(options, handle_token=GLib.Variant("s", token))
    answer = []

    def response(_c, _s, _p, _i, _n, params):
        answer.extend(params.unpack())
        loop.quit()

    sub = bus.signal_subscribe(NAME, "org.freedesktop.portal.Request", "Response",
                               f"{PATH}/request/{me}/{token}", None,
                               Gio.DBusSignalFlags.NONE, response)
    bus.call_sync(NAME, PATH, f"org.freedesktop.portal.{interface}", method,
                  GLib.Variant(signature, (*args, options)), None,
                  Gio.DBusCallFlags.NONE, -1)
    loop.run()
    bus.signal_unsubscribe(sub)
    return answer


def share(types, persist, token=None):
    code, result = request("ScreenCast", "CreateSession", "(a{sv})", (),
                           {"session_handle_token": GLib.Variant("s", "s1")})
    assert code == 0, f"CreateSession {code}"
    session = result["session_handle"]

    def closed(*_):
        say("closed")
        loop.quit()

    bus.signal_subscribe(NAME, "org.freedesktop.portal.Session", "Closed", session,
                         None, Gio.DBusSignalFlags.NONE, closed)
    options = {"types": GLib.Variant("u", types), "cursor_mode": GLib.Variant("u", 2),
               "persist_mode": GLib.Variant("u", persist)}
    if token:
        options["restore_token"] = GLib.Variant("s", token)
    code, _ = request("ScreenCast", "SelectSources", "(oa{sv})", (session,), options)
    assert code == 0, f"SelectSources {code}"
    code, result = request("ScreenCast", "Start", "(osa{sv})", (session, ""), {})
    if code != 0:
        say("refused", code)
        return
    node, info = result["streams"][0]
    say("node", node, info["size"][0], info["size"][1], info["source_type"])
    say("token", result.get("restore_token", "-"))
    reply, fds = bus.call_with_unix_fd_list_sync(
        NAME, PATH, "org.freedesktop.portal.ScreenCast", "OpenPipeWireRemote",
        GLib.Variant("(oa{sv})", (session, {})), None, Gio.DBusCallFlags.NONE, -1, None)
    fd = fds.get(reply.unpack()[0])
    os.set_inheritable(fd, True)

    def command(line):
        words = line.split()
        if words[0] == "stream":  # keep consuming, one PNG per picture
            subprocess.Popen(
                ["gst-launch-1.0", "-q", "pipewiresrc", f"fd={fd}", f"path={node}",
                 "keepalive-time=0", "!", "videoconvert", "!", "pngenc", "!",
                 "multifilesink", f"location={words[1]}", "max-files=3"],
                pass_fds=(fd,))
            say("streaming")
        elif words[0] == "count":  # keep consuming; words[2] counts the lines
            out = open(words[1], "w")
            gst = subprocess.Popen(
                # Shrunk to 16x10 BGRx: 640 bytes a picture, easy to count.
                ["gst-launch-1.0", "-q", "pipewiresrc", f"fd={fd}", f"path={node}", "!",
                 "videoscale", "method=nearest-neighbour", "!",
                 "video/x-raw,width=16,height=10", "!", "fdsink", "fd=1"],
                pass_fds=(fd,), stdout=subprocess.PIPE)
            subprocess.Popen(["python3", "-I", words[2]], stdin=gst.stdout, stdout=out)
            say("streaming")
        elif words[0] == "close":
            bus.call_sync(NAME, session, "org.freedesktop.portal.Session", "Close",
                          None, None, Gio.DBusCallFlags.NONE, -1)
            say("closed-by-us")
            loop.quit()

    def readable(source, condition):
        line = sys.stdin.readline()
        if not line:
            loop.quit()
            return False
        command(line)
        return True

    GLib.io_add_watch(sys.stdin, GLib.IOCondition.IN, readable)
    loop.run()


def shot(interactive):
    code, result = request("Screenshot", "Screenshot", "(sa{sv})", ("",),
                           {"interactive": GLib.Variant("b", interactive)})
    say("shot", code, result.get("uri", "-"))


if sys.argv[1] == "share":
    share(int(sys.argv[2]), int(sys.argv[3]), *sys.argv[4:])
else:
    shot(sys.argv[2] == "1")
