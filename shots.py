import base64, os, subprocess, sys, time
import desktop_test as d
W, H = 3840, 2160
real = subprocess.Popen
def popen(cmd, *a, **k):
    cmd = [c.replace("virtio-vga,id=video0,max_outputs=2", f"virtio-vga,id=video0,xres={W},yres={H}") for c in cmd]
    cmd[cmd.index("-m") + 1] = "6144"
    return real(cmd, *a, **k)
subprocess.Popen = popen
iso, out = sys.argv[1:]

with d.Desktop(out, iso, False) as vm:
    print("agent after", vm.ready(300), flush=True)
    d.until(lambda: vm.outputs(), 120, 2)
    print(vm.outputs(), flush=True)
    def put(path, text, mode="644"):
        b = base64.b64encode(text.encode()).decode()
        vm.sh(f"mkdir -p $(dirname {path}); echo {b} | base64 -d >{path}; chmod {mode} {path}; chown live: {path}", check=True)
    def user(cmd, wait=4):
        put("/home/live/.run.sh", cmd)
        print(cmd[:60], vm.sh("u=$(id -u live); w=$(ls /run/user/$u/ | grep -E '^(nexus-)?wayland-[0-9]+$' | tail -1); s=$(ls /run/user/$u/nexus-wayland-*.sock | tail -1); "
              "cd /home/live; setsid runuser -u live -- env HOME=/home/live USER=live SHELL=/usr/bin/zsh LANG=C.UTF-8 XDG_RUNTIME_DIR=/run/user/$u WAYLAND_DISPLAY=$w NEXUS_SOCKET=$s XDG_CURRENT_DESKTOP=NexusOS "
              "DBUS_SESSION_BUS_ADDRESS=unix:path=/run/user/$u/bus sh /home/live/.run.sh >/tmp/run.log 2>&1 </dev/null & sleep 1; cat /tmp/run.log"), flush=True)
        time.sleep(wait)
    def rect(app):
        return next((w["rect"] for w in vm.windows() if w["app_id"] == app), None)
    def place(app, x, y, scale=2):
        r = rect(app)
        if not r: print("no window", app, [w["app_id"] for w in vm.windows()], flush=True); return
        # hold the title bar where nothing else is: three quarters along
        gx, gy = r["x"] + r["w"] * 0.62, r["y"] + 14
        tx, ty = gx + x - r["x"], gy + y - r["y"]
        s = lambda v: v * scale
        vm.move(s(gx), s(gy), W, H)
        btn = lambda down: vm.qmp.cmd("input-send-event", events=[{"type": "btn", "data": {"down": down, "button": "left"}}])
        btn(True); time.sleep(.3)
        for i in range(1, 11):
            vm.move(s(gx + (tx - gx) * i / 10), s(gy + (ty - gy) * i / 10), W, H)
        time.sleep(.3); btn(False); time.sleep(1)
        print(app, "wanted", x, y, "is", rect(app), flush=True)
    def shot(name):
        vm.move(W - 700, 300, W, H); time.sleep(1.5); vm.shot(name); print("shot", name, flush=True)
    def close_all():
        for w in vm.windows(): vm.nexus(f"close {w['id']}")
        time.sleep(2)
    conf = "/home/live/.config/nexus/settings.toml"
    vm.sh("timedatectl set-timezone Asia/Kolkata; pkill -f live-welcome; pkill notify-send")
    put(conf, """[power]
lock_after_s = 0
[appearance]
dark = true
[display]
scale = 2.0
[taskbar]
pins = ["org.nexusos.Files", "org.nexusos.Terminal", "firefox", "org.nexusos.Photos", "org.nexusos.Music", "org.nexusos.Calendar", "org.nexusos.Settings"]
""")
    print(vm.nexus("reload-config")); time.sleep(5); print(vm.outputs(), flush=True)
    vm.sh("cd /home/live; for d in Desktop Documents Downloads Music Pictures Videos Projects; do mkdir -p $d; done; mkdir -p Documents/Budget Documents/Letters; chown -R live: /home/live")
    put("/home/live/Documents/Ideas.txt", "Ideas\n\n- A calmer start screen\n- Faster search in Files\n- A darker night mode\n")
    print(vm.sh("ls /usr/bin | grep ^nexus-; ls /home/live; ls /run/user/$(id -u live)"), flush=True)
    time.sleep(22)
    shot("01-desktop")
    vm.key("meta_l"); time.sleep(2); shot("02-start")
    vm.type("cal"); time.sleep(2); shot("03-search"); vm.key("esc"); time.sleep(1); vm.key("esc")
    user("nexus-files"); user("nexus-terminal")
    for a in ("org.nexusos.Terminal",):
        time.sleep(3); vm.type("fastfetch\n"); time.sleep(4)
    print(vm.windows(), flush=True)
    place("org.nexusos.Files", 130, 90); place("org.nexusos.Terminal", 820, 330)
    shot("04-files-terminal")
    user("nexus-calendar"); user("nexus-calc"); user("nexus-edit /home/live/Documents/Ideas.txt"); user("nexus-weather")
    shot("05-many")
    vm.key("meta_l", "tab"); time.sleep(3); shot("06-overview"); vm.key("esc"); time.sleep(1)
    close_all()
    for i, (cmd, name) in enumerate([("nexus-settings", "settings"), ("nexus-calendar", "calendar"), ("nexus-files", "files"), ("nexus-tasks", "tasks"), ("nexus-clock", "clock"), ("nexus-calc", "calc")]):
        user(cmd, 5); shot(f"1{i}-{name}"); close_all()
    user("nexus-terminal", 5); vm.type("fastfetch\n"); time.sleep(4); shot("16-terminal"); close_all()
    vm.key("meta_l", "a"); time.sleep(2); shot("17-quick"); vm.key("esc"); time.sleep(1)
    # The installer from the ISO, with a stand-in for the disk (setup-engine.py).
    put("/home/live/engine.py", open("setup-engine.py").read())
    user("NEXUS_SETUP_ENGINE='python3 /home/live/engine.py' NEXUS_SETUP_DEBUG=/run/user/$(id -u)/setup.sock nexus-setup", 6)
    shot("20-setup-1")
    for i in range(2, 5):
        r = (vm.windows() or [{}])[-1].get("rect")
        if not r: break
        vm.click((r["x"] + r["w"] - 70) * 2, (r["y"] + r["h"] - 30) * 2, W, H); time.sleep(3); shot(f"20-setup-{i}")
    print("done", flush=True)
