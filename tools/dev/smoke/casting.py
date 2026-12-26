"""The person's clicks for casting.sh: one program that stays on the bus, as
the shell does. Runs only inside the test container."""

import os
import sys
import time

import dbus

out = sys.argv[1]
movie = sys.argv[2]
if not os.path.exists("/.dockerenv"):
    sys.exit(2)

bus = dbus.SessionBus()
cast = dbus.Interface(bus.get_object("org.nexusos.Cast1", "/org/nexusos/Cast1"), "org.nexusos.Cast1")


def fail(why):
    print("FAIL:", why, "status", [str(x) for x in cast.Status()])
    sys.exit(1)


def until(what, test, seconds=30):
    end = time.time() + seconds
    while time.time() < end:
        if test():
            return
        time.sleep(0.2)
    fail(what)


def log(device):
    try:
        with open(f"{out}/{device}/log") as f:
            return f.read()
    except FileNotFoundError:
        return ""


def casting():
    state = str(cast.Status()[0])
    if state == "failed":
        fail("the cast failed")
    return state == "casting"


def stop():
    cast.Stop()
    until("idle after stop", lambda: str(cast.Status()[0]) == "idle")


cast.Open()
names = {}


def all_found():
    for ident, name, kind in cast.List()[0]:
        names[str(kind)] = str(ident)
    return {"chromecast", "speaker", "dlna", "miracast"} <= set(names)


until(f"devices, have {names}", all_found)
print("ok found", sorted(names))

# A file to the Chromecast, pause, stop.
cast.File(names["chromecast"], movie)
until("chromecast file", casting)
until("chromecast fetched", lambda: "fetched" in log("chromecast"))
media = bus.get_object("org.mpris.MediaPlayer2.nexuscast", "/org/mpris/MediaPlayer2")
media.PlayPause(dbus_interface="org.mpris.MediaPlayer2.Player")
until("pause reached the device", lambda: "PAUSE" in log("chromecast"))
stop()
until("stop reached the device", lambda: "STOP" in log("chromecast"))
os.rename(f"{out}/chromecast/log", f"{out}/chromecast/log.file")
print("ok chromecast file")


def mode(what):
    with open(f"{out}/chromecast/mode", "w") as f:
        f.write(what)


# All sound to a Cast speaker: as one endless file, and to one that refuses
# that, in pieces.
cast.Sound(names["speaker"])
until("speaker", casting)
if "stream" not in log("chromecast"):
    fail("the speaker did not get the endless file")
stop()
mode("pieces")
cast.Sound(names["speaker"])
until("speaker, pieces", casting)
stop()
os.rename(f"{out}/chromecast/live.ts", f"{out}/chromecast/sound.ts")
os.rename(f"{out}/chromecast/log", f"{out}/chromecast/log.sound")
print("ok speaker")

# The screen to the Chromecast, as a live stream.
# This one refuses the endless file and gets the pieces.
cast.Screen(names["chromecast"])
until("chromecast screen, pieces", casting)
if "picture and sound" not in log("chromecast"):
    fail("the television did not get the pieces")
stop()
mode("")
cast.Screen(names["chromecast"])
until("chromecast screen", casting)
if "stream" not in log("chromecast"):
    fail("the television did not get the endless file")
stop()
print("ok chromecast screen")

# A file to the DLNA television.
cast.File(names["dlna"], movie)
until("dlna file", casting)
until("dlna fetched", lambda: "fetched" in log("dlna"))
stop()
until("stop reached the television", lambda: "stop" in log("dlna"))
print("ok dlna file")


def refused():
    state, note = str(cast.Status()[0]), str(cast.Status()[3])
    if state == "casting":
        fail("said it was casting while the television showed nothing")
    return note if state == "failed" else ""


# "Casting" only once the television says it plays.
os.rename(f"{out}/chromecast/log", f"{out}/chromecast/log.screen")
mode("slow")
cast.Screen(names["chromecast"])
until("LOAD", lambda: "load" in log("chromecast"))
time.sleep(2)
if str(cast.Status()[0]) != "connecting":
    fail("casting before the television played")
until("casting once it plays", casting)
stop()
print("ok casting means playing")

# A player that fails, and one that stays busy: an end and a plain sentence.
for what, sentence, seconds in [
    ("error", "The device could not play this.", 30),
    ("stuck", "The device showed no picture.", 55),
]:
    mode(what)
    loads = log("chromecast").count("load ")
    cast.Screen(names["chromecast"])
    until(f"{what}: LOAD", lambda: log("chromecast").count("load ") > loads)
    begun = time.time()
    until(f"{what}: the cast ends", refused, seconds)
    took = time.time() - begun
    if refused() != sentence:
        fail(f"{what}: said {refused()!r}")
    if log("chromecast").count("load ") != loads + 2:
        fail(f"{what}: not both ways were tried")
    # Without a picture it is given 12 s for the one way and 20 s for the
    # other, no less and not much more. The pretend one looks for 6 s first.
    if what == "stuck" and not 30 <= took <= 45:
        fail(f"stuck: ended after {took:.1f} s, not 32 to 40")
    print(f"ok chromecast {what}: {sentence!r} {took:.1f} s after LOAD")
mode("")
cast.Stop()

# The screen to the Miracast sink.
cast.Screen(names["miracast"])
until("miracast screen", casting)
time.sleep(4)
stop()
until("teardown reached the screen", lambda: "teardown" in log("miracast"))
print("ok miracast screen")
cast.Close()
