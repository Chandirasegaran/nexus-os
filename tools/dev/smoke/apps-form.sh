# The form an archive is installed with: filled in from the package, changed,
# refused for a taken command name, upgraded, edited, uninstalled; and one
# package that says nothing and has no picture. Only in a container.
# accounts
# shellcheck shell=bash
[[ -f /.dockerenv ]] || { echo "SKIP [apps-form]: only in a container"; exit 0; }
. "$(dirname "${BASH_SOURCE[0]}")/lib.sh"
export NEXUS_APPS_DEBUG=$XDG_RUNTIME_DIR/apps.sock XDG_DATA_HOME=$HOME/data XDG_CACHE_HOME=$HOME/cache
mkdir -p "$XDG_CONFIG_HOME/nexus" "$XDG_DATA_HOME"
printf '[appearance]\ndark = false\n' >"$XDG_CONFIG_HOME/nexus/settings.toml"

# bubblewrap cannot make namespaces here: a stand-in that only translates the
# bound paths, in this throwaway container.
if ! bwrap --unshare-all --ro-bind / / true 2>/dev/null; then
    echo "NOTE [$name]: no real bubblewrap here, a stand-in takes its place"
    cp /usr/bin/bwrap "$XDG_RUNTIME_DIR/bwrap.real"
    trap 'cp "$XDG_RUNTIME_DIR/bwrap.real" /usr/bin/bwrap; kill $(jobs -p) 2>/dev/null || true' EXIT
    cat >/usr/bin/bwrap <<'PY'
#!/usr/bin/python3
import os, sys
a, i, at, cwd = sys.argv[1:], 0, {}, None
takes = {"--setenv": 2, "--ro-bind": 2, "--bind": 2, "--ro-bind-try": 2, "--symlink": 2,
         "--proc": 1, "--dev": 1, "--tmpfs": 1, "--chdir": 1}
while i < len(a) and a[i].startswith("--"):
    n = takes.get(a[i], 0)
    if a[i] in ("--ro-bind", "--bind") and a[i + 2].startswith("/run/"):
        at[a[i + 2]] = a[i + 1]
    if a[i] == "--chdir":
        cwd = a[i + 1]
    i += n + 1
def real(w):
    for to, src in at.items():
        if w == to or w.startswith(to + "/"):
            return src + w[len(to):]
    return w
if cwd:
    os.chdir(real(cwd))
words = [real(w) for w in a[i:]]
os.execv(words[0], words)
PY
    chmod 755 /usr/bin/bwrap
fi

# An Electron-like program: its name, version and two of its pictures are
# inside resources/app.asar, one more in the icon theme folder.
made=$XDG_RUNTIME_DIR/made
mkdir -p "$made/pics"
convert -size 256x256 xc:'#c0392b' "PNG32:$made/pics/icon.png"
convert -size 128x128 xc:'#27ae60' "PNG32:$made/pics/logo.png"
convert -size 128x128 xc:'#2980b9' "PNG32:$made/pics/theme.png"
convert -size 96x96 xc:'#f39c12' "PNG32:$HOME/mine.png"
build() { # version
    local d=$made/$1/AcmeNotes
    mkdir -p "$d/resources" "$d/usr/share/icons/hicolor/128x128/apps"
    cp /usr/bin/foot "$d/acme-notes"
    printf '\x7fELF....' >"$d/acme-helper"
    chmod 755 "$d/acme-helper"
    cp "$made/pics/theme.png" "$d/usr/share/icons/hicolor/128x128/apps/acme-notes.png"
    python3 - "$d/resources/app.asar" "$1" "$made/pics" <<'PY'
import json, struct, sys
out, version, pics = sys.argv[1:]
files = {
    "package.json": json.dumps({"name": "acme-notes", "productName": "Acme Notes", "version": version}).encode(),
    "build/icon.png": open(pics + "/icon.png", "rb").read(),
    "assets/logo.png": open(pics + "/logo.png", "rb").read(),
}
tree, data = {"files": {}}, b""
for name, body in files.items():
    node = tree
    *folders, last = name.split("/")
    for f in folders:
        node = node["files"].setdefault(f, {"files": {}})
    node["files"][last] = {"size": len(body), "offset": str(len(data))}
    data += body
head = json.dumps(tree).encode()
padded = head + b"\0" * (-len(head) % 4)
open(out, "wb").write(struct.pack("<4I", 4, len(padded) + 8, len(padded) + 4, len(head)) + padded + data)
PY
    tar -C "$made/$1" -czf "$HOME/acme-notes-$1.tar.gz" AcmeNotes
}
build 3.2.1
build 4.0
# Says nothing about itself but what --version prints.
mkdir -p "$made/plain/plain-tool"
printf '#!/bin/sh\necho "plain-tool 4.5.6"\n' >"$made/plain/plain-tool/plain-tool"
chmod 755 "$made/plain/plain-tool/plain-tool"
tar -C "$made/plain" -czf "$HOME/plain-tool.tar.gz" plain-tool

dbg() {
    python3 -c 'import socket,os,sys
s=socket.socket(socket.AF_UNIX); s.connect(os.environ["NEXUS_APPS_DEBUG"]); s.sendall((sys.argv[1]+"\n").encode())
sys.stdout.write(s.makefile().read())' "$1"
}
st() {
    dbg state | python3 -c 'import json,sys
s=json.load(sys.stdin); a=s["windows"][-1]["app"]
v=eval(sys.argv[1])
print(str(v).lower() if isinstance(v,bool) else "" if v is None else v)' "$1"
}
is() { expect "$1" "$2" st "$3"; }
shot() { sleep 0.8; import -window root "$out/$1.png"; }
theme() {
    printf '[appearance]\ndark = %s\n' "$1" >"$XDG_CONFIG_HOME/nexus/settings.toml"
    sleep 1.5
}
# both NAME: the same picture light and dark.
both() {
    shot "$1-light"
    theme true
    shot "$1-dark"
    theme false
}
open_form() { # file
    env WAYLAND_DISPLAY="$sock" "$bin/nexus-apps" "$HOME/$1" >>"$out/apps.log" 2>&1 &
    for _ in $(seq 100); do [[ -n $(st 'a["sheet"]["app"]' 2>/dev/null || true) ]] && break; sleep 0.1; done
}
size_of() { msg windows | python3 -c 'import json,sys; r=json.load(sys.stdin)["windows"][-1]["rect"]; print(r["w"], r["h"])'; }
# As on a small screen: the window 640 by 480, dragged by its corner before
# any sheet covers it. Files opened later come to this window.
shrink() {
    env WAYLAND_DISPLAY="$sock" "$bin/nexus-apps" >>"$out/apps.log" 2>&1 &
    for _ in $(seq 100); do [[ -n $(st 'a["page"]' 2>/dev/null || true) ]] && break; sleep 0.1; done
    sleep 1
    local x y w h
    read -r x y w h <<<"$(msg windows | python3 -c 'import json,sys; r=json.load(sys.stdin)["windows"][-1]["rect"]; print(r["x"], r["y"], r["w"], r["h"])')"
    drag $((x + w - 3)) $((y + h - 3)) $((x + 640 - 3)) $((y + 480 - 3))
    expect "the window is 640 by 480" "640 480" size_of
}
form() { is "$1" "$2" "a[\"sheet\"][\"$3\"]"; }
closed() { is "$1" '' 'a["sheet"]'; }
# tabs N
tabs() { for _ in $(seq "$1"); do key Tab; done; }
retype() { key ctrl+a; xdotool type --delay 40 -- "$1"; sleep 0.4; }

start_comp a
[[ -z ${SMALL:-} ]] || shrink

# 1. Filled in from the package.
open_form acme-notes-3.2.1.tar.gz
form "the name from the asar" "Acme Notes" app
form "the version" 3.2.1 version
form "the menu group" Utility category
form "a command is offered" acme-notes command
form "three pictures to choose from" 3 icons
form "two programs" 2 programs
form "the likely one first" AcmeNotes/acme-notes program
both filled
pass "the form is filled in from the package"
if [[ -n ${SMALL:-} ]]; then
    # The wheel over the form reaches its end, and comes back. The pointer is
    # taken away for the pictures: it lights up what it is over.
    read -r x y w h <<<"$(msg windows | python3 -c 'import json,sys; r=json.load(sys.stdin)["windows"][-1]["rect"]; print(r["x"], r["y"], r["w"], r["h"])')"
    wheel() { # button picture
        move $((x + w / 2)) $((y + h / 2))
        xdotool click --repeat 30 --delay 20 "$1"
        move $((x + 10)) $((y + h - 10))
        shot "$2"
    }
    wheel 4 top-light
    wheel 5 scrolled-light
    (($(differ top-light scrolled-light) > 5000)) || fail "the form does not scroll"
    wheel 4 back-light
    (($(differ top-light back-light) < 500)) || fail "the form does not scroll back"
    pass "the form scrolls by the wheel at 640 by 480"
fi

# 2. Changed by keyboard: picture, name, group, a command that is taken.
tabs 1
key Right
form "the second picture" 1 icon
tabs 2
retype "Acme Writer"
form "the name typed" "Acme Writer" app
tabs 3
key Right
form "another group" Network category
tabs 1
retype ls
form "a system command is refused" "That command already exists" command_wrong
both wrong
key Return
sleep 0.5
form "Enter does not install a wrong form" ls command
retype -x
form "a dash is refused" "Cannot start with - or ." command_wrong
retype acme
form "a free name is taken" '' command_wrong
both changed
key Return
closed "installed"
is "in the list" true '"Acme Writer" in a["rows"]'
entry=$XDG_DATA_HOME/applications/nexus-app-acme-notes.desktop
run=$XDG_DATA_HOME/nexus-apps/acme-notes
grep -q '^Name=Acme Writer$' "$entry" || fail "name: $(cat "$entry")"
grep -q '^Categories=Network;$' "$entry" || fail "group: $(cat "$entry")"
cmp -s "$run/files/.nexus-icon.png" "$made/pics/icon.png" || fail "not the chosen picture"
grep -q "files/AcmeNotes/acme-notes' \"\\\$@\"" "$HOME/.local/bin/acme" || fail "no command: $(cat "$HOME/.local/bin/acme")"
[[ -x $HOME/.local/bin/acme ]] || fail "the command cannot be run"
pass "what was chosen is installed"

# 3. A newer version starts from what was chosen.
open_form acme-notes-4.0.tar.gz
form "it replaces" 3.2.1 replaces
form "the button says so" Replace verb
form "the name is kept" "Acme Writer" app
form "the command is kept" acme command
form "the group is kept" Network category
form "the new version" 4.0 version
both upgrade
key Return
closed "upgraded"
grep -q '^Name=Acme Writer$' "$entry" || fail "name after upgrade"
cmp -s "$run/files/.nexus-icon.png" "$made/pics/icon.png" || fail "the chosen picture is gone"
[[ -x $HOME/.local/bin/acme ]] || fail "the command is gone"
pass "an upgrade keeps the choices"

# 4. A package that says nothing: asked for its version, no picture.
open_form plain-tool.tar.gz
form "its version is asked in the box" 4.5.6 version
form "no picture" 0 icons
both nopicture
key Escape
closed "cancelled"
[[ -z $(find "$XDG_DATA_HOME/nexus-apps" -maxdepth 1 -name '.stage-*') ]] || fail "a staging folder stayed"
pass "no picture, version from --version, Escape leaves nothing"

# 5. Edit: another command, and a picture chosen in our file window.
xdp=/usr/libexec/xdg-desktop-portal
portal=
if [[ -x $xdp && -z ${SMALL:-} ]]; then
    export NEXUS_PORTAL_FILES_DEBUG="$XDG_RUNTIME_DIR/picker.sock" XDG_CURRENT_DESKTOP=NexusOS
    export XDG_DESKTOP_PORTAL_DIR="$XDG_RUNTIME_DIR/portals"
    mkdir -p "$XDG_DESKTOP_PORTAL_DIR"
    cp "$root/crates/nexus-portal/data/nexus.portal" "$root/crates/nexus-portal/data/nexusos-portals.conf" "$XDG_DESKTOP_PORTAL_DIR/"
    env WAYLAND_DISPLAY="$sock" "$bin/nexus-portal" >"$out/portal.log" 2>&1 &
    # Ours must be there before the system's one starts.
    gdbus wait --session --timeout 20 org.freedesktop.impl.portal.desktop.nexus
    # The bus may have started one already, which does not know of ours.
    env WAYLAND_DISPLAY="$sock" "$xdp" --replace >"$out/xdp.log" 2>&1 &
    sleep 1
    gdbus wait --session --timeout 20 org.freedesktop.portal.Desktop
    portal=yes
fi
# The Edit button of the first row, by mouse.
read -r x y w h <<<"$(msg windows | python3 -c 'import json,sys; r=json.load(sys.stdin)["windows"][-1]["rect"]; print(r["x"], r["y"], r["w"], r["h"])')"
click $((x + w - 150)) $((y + 138))
form "a click on Edit opens the form" Save verb
pass "Edit opens by mouse"
key Escape
closed "Edit cancelled"
[[ -x $run/files/AcmeNotes/acme-notes ]] || fail "cancelling Edit removed the app"
key F2
form "Edit opens the same form" "Acme Writer" app
form "it saves" Save verb
form "its command" acme command
form "its pictures, without unpacking" 3 icons
both edit
if [[ -n $portal ]]; then
    tabs 2
    key Return
    for _ in $(seq 150); do [[ -S $NEXUS_PORTAL_FILES_DEBUG && $(msg windows | grep -o '"id"' | wc -l) -ge 2 ]] && break; sleep 0.1; done
    sleep 1
    shot chooser
    text_in mine
    key Return
    form "the chosen picture joins them" 4 icons
    form "and is taken" 3 icon
    tabs 5
else
    tabs 7
fi
retype acme-writer
key Return
closed "saved"
[[ ! -e $HOME/.local/bin/acme && -x $HOME/.local/bin/acme-writer ]] || fail "the command was not renamed: $(ls "$HOME/.local/bin")"
if [[ -n $portal ]]; then
    icon=$(sed -n 's/^Icon=//p' "$entry")
    [[ $icon != "$run/files/.nexus-icon.png" && -f $icon ]] || fail "the picture did not change: $icon"
fi
pass "edited without unpacking again"

# 6. Uninstall takes the command with it.
shot list-light
key Delete
for _ in $(seq 100); do [[ $(dbg state | grep -c '"overlay":"dialog"') == 1 ]] && break; sleep 0.1; done
shot uninstall
key Return
is "uninstalled" false '"Acme Writer" in a["rows"]'
[[ ! -e $HOME/.local/bin/acme-writer && ! -e $entry ]] || fail "something stayed: $(ls "$HOME/.local/bin")"
pass "uninstall removes the command"
