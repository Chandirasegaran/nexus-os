# Disk warnings: nexus-disks against a stand-in UDisks2 on a bus of the
# scenario's own, small file systems that are filled, a stand-in notification
# service that counts what is said, then the real notices and Files' Disks page.
# Needs python3-dbusmock; the part about room needs root and a loop device.
# shellcheck shell=bash
. "$(dirname "${BASH_SOURCE[0]}")/lib.sh"
if ! python3 -c 'import dbusmock' 2>/dev/null; then
    echo "SKIP [$name]: no python3-dbusmock in this image"
    exit 0
fi
export NEXUS_FILES_DEBUG=$XDG_RUNTIME_DIR/files.sock XDG_DATA_HOME=$HOME/data XDG_CACHE_HOME=$HOME/cache
# What was told stays off the disk that the test fills.
export XDG_STATE_HOME=$XDG_RUNTIME_DIR/state NEXUS_DISKS_BOOT_ID=first
mkdir -p "$XDG_CONFIG_HOME/nexus" "$XDG_DATA_HOME" "$XDG_RUNTIME_DIR/stubs"
conf=$XDG_CONFIG_HOME/nexus/settings.toml
printf '[appearance]\ndark = true\n' >"$conf"

# What the buttons would start.
for p in nexus-files baobab nexus-apps; do
    printf '#!/bin/sh\necho "%s $*" >>"%s/opened.log"\n' "$p" "$out" >"$XDG_RUNTIME_DIR/stubs/$p"
    chmod +x "$XDG_RUNTIME_DIR/stubs/$p"
done
touch "$out/opened.log"

disk=$XDG_RUNTIME_DIR/disk
cleanup() {
    kill $(jobs -p) 2>/dev/null || true
    mountpoint -q "$disk" 2>/dev/null && umount -l "$disk"
    return 0
}
trap cleanup EXIT

cat >"$XDG_RUNTIME_DIR/system.conf" <<CONF
<busconfig><type>session</type><listen>unix:path=$XDG_RUNTIME_DIR/system.bus</listen>
<policy context="default"><allow send_destination="*" eavesdrop="true"/><allow eavesdrop="true"/><allow own="*"/></policy></busconfig>
CONF
dbus-daemon --config-file "$XDG_RUNTIME_DIR/system.conf" --nofork >"$out/dbus.log" 2>&1 &
export DBUS_SYSTEM_BUS_ADDRESS="unix:path=$XDG_RUNTIME_DIR/system.bus"
for _ in $(seq 100); do [[ -S "$XDG_RUNTIME_DIR/system.bus" ]] && break; sleep 0.05; done
python3 -m dbusmock --system -m org.freedesktop.UDisks2 /org/freedesktop/UDisks2 org.freedesktop.DBus.ObjectManager >"$out/udisks.log" 2>&1 &
mock() { python3 -B "$root/tools/dev/smoke/disks-mocks.py" "$@"; }

# The notification service that counts.
python3 -m dbusmock --template notification_daemon >"$out/notify.log" 2>&1 &
counter=$!
note() { # method args...
    gdbus call --session -d org.freedesktop.Notifications -o /org/freedesktop/Notifications -m "$@"
}
for _ in $(seq 100); do note org.freedesktop.Notifications.GetServerInformation >/dev/null 2>&1 && break; sleep 0.1; done
# The calls of Notify so far, one a line: summary | body | urgency | actions.
said() {
    python3 -c '
import dbus
o = dbus.SessionBus().get_object("org.freedesktop.Notifications", "/org/freedesktop/Notifications")
for _, method, a in o.GetCalls(dbus_interface="org.freedesktop.DBus.Mock"):
    if method == "Notify":
        print(a[3], "|", a[4], "|", int(a[6]["urgency"]), "|", ",".join(a[5]))'
}
count() { said | wc -l; }
press() { # id
    note org.freedesktop.DBus.Mock.EmitSignal org.freedesktop.Notifications ActionInvoked us "[<uint32 $1>, <'open'>]" >/dev/null
}

watch_disks() { env PATH="$XDG_RUNTIME_DIR/stubs:$PATH" "$@" "$bin/nexus-disks" >>"$out/disks.log" 2>&1; }
# Nothing to say: it must end by itself, and say nothing.
quiet() { # what
    local before
    before=$(count)
    watch_disks timeout 20 env || fail "$1: did not end by itself ($(cat "$out/disks.log"))"
    [[ $(count) == "$before" ]] || fail "$1: said $(said | tail -n 1)"
}
# Something to say: it stays for the button.
pid=""
told() { # what count env...
    local what="$1" want="$2"
    shift 2
    env PATH="$XDG_RUNTIME_DIR/stubs:$PATH" "$@" "$bin/nexus-disks" >>"$out/disks.log" 2>&1 &
    pid=$!
    expect "$what" "$want" count
    sleep 0.5
    kill -0 $pid 2>/dev/null || fail "$what: did not stay for its button"
    [[ $(count) == "$want" ]] || fail "$what: said more: $(said)"
}
away() { kill $pid 2>/dev/null || true; wait $pid 2>/dev/null || true; }
ended() { for _ in $(seq 50); do kill -0 $pid 2>/dev/null || return 0; sleep 0.1; done; fail "$1: still running"; }

# Nothing of the person's is ever changed, moved or deleted: every file under
# the given folders, with its size, time, rights and contents. The one file left
# out is the program's own.
snapshot() { # folders...
    find "$@" ! -path "$XDG_STATE_HOME/nexus/disks-said.json" \( -type f -o -type l \) -printf '%p %s %T@ %m %l\n' | sort
    find "$@" ! -path "$XDG_STATE_HOME/nexus/disks-said.json" -type f -print0 | sort -z | xargs -0 -r sha256sum
    find "$@" -mindepth 1 -type d -printf '%p %m\n' | sort
}
# What a person would miss: in Trash, in Downloads, among their documents.
precious() { # home
    mkdir -p "$1/Downloads" "$1/Documents" "$1/.local/share/Trash/files" "$1/.local/share/Trash/info" "$1/.cache"
    echo film >"$1/Downloads/film.mp4"
    echo letter >"$1/Documents/letter.txt"
    echo old >"$1/.local/share/Trash/files/old.txt"
    printf '[Trash Info]\nPath=/old.txt\nDeletionDate=2000-01-01T00:00:00\n' >"$1/.local/share/Trash/info/old.txt.trashinfo"
    echo thumb >"$1/.cache/thumb"
}
untouched() { # what before folders...
    local what="$1" before="$2"
    shift 2
    diff <(echo "$before") <(snapshot "$@") || fail "$what: files changed"
}

# --- Health ---------------------------------------------------------------
mock drive System "Samsung SSD 860" 500 sda1 / ata
mock drive Fast "Fast NVMe" 1000 nvme0n1p1 - nvme
mock drive STICK "Cheap Stick" 16 sdc1 - none
mock drive Old "Old <b>Disk</b>" 250 sdd1 - ata
mock set Old SmartFailing=true SmartUpdated=0
quiet "healthy, a stick, no data"
mock set Fast SmartCriticalWarning=temperature
quiet "only a high temperature"
pass "a healthy disk, a USB stick and a disk without data bring nothing"

mock set System SmartFailing=true
precious "$HOME"
before=$(snapshot "$HOME" "$XDG_CONFIG_HOME")
told "a failing disk" 1
grep -qF "A disk is failing | Samsung SSD 860 (500 GB) says it may stop working. Copy your files to another disk now. | 2 | default,Open,open,Show disk" <<<"$(said)" ||
    fail "the words: $(said)"
away
quiet "the same start"
untouched "a failing disk" "$before" "$HOME" "$XDG_CONFIG_HOME"
[[ $(find "$XDG_STATE_HOME" -type f) == "$XDG_STATE_HOME/nexus/disks-said.json" ]] ||
    fail "files of its own: $(find "$XDG_STATE_HOME" -type f)"
pass "a failing disk is told once; only its own state file is written"

export NEXUS_DISKS_BOOT_ID=second
told "after a restart" 2
press 2
ended "after the button"
expect "Show disk" "nexus-files --disks" tail -n 1 "$out/opened.log"
pass "told again after a restart; its button opens the Disks page"

mock set System SmartFailing=false
mock set Fast SmartCriticalWarning=spare,temperature
told "a failing NVMe disk" 3
[[ $(said | tail -n 1) == *"Fast NVMe (1 TB)"* ]] || fail "which: $(said | tail -n 1)"
away
pass "an NVMe warning that means loss is told"

# --- Room -------------------------------------------------------------------
mock set Fast SmartCriticalWarning=
if [[ $(id -u) == 0 ]] && mkdir -p "$disk" && truncate -s 200M "$XDG_RUNTIME_DIR/disk.img" &&
    mkfs.ext4 -q "$XDG_RUNTIME_DIR/disk.img" && mount -o loop "$XDG_RUNTIME_DIR/disk.img" "$disk" 2>/dev/null; then
    home=$HOME
    export HOME=$disk
    # leave MB: fill the small disk until this much is free for a normal user.
    leave() {
        rm -f "$disk/filler"
        sync
        local free
        free=$(df --output=avail -B1M "$disk" | tail -n 1)
        [[ $(findmnt -n -o TARGET -T "$disk") == "$disk" ]] || fail "not the small disk"
        head -c "$((free - $1))M" /dev/zero >"$disk/filler"
        sync
    }
    precious "$disk"
    quiet "room enough"
    printf '[notifications]\ndo_not_disturb = true\n' >>"$conf"
    leave 6
    quiet "do not disturb"
    printf '[appearance]\ndark = true\n' >"$conf"
    sync
    before=$(snapshot "$disk" "$XDG_CONFIG_HOME")
    told "nearly full" 4
    line=$(said | tail -n 1)
    [[ $line == "Your disk is nearly full | "*" MB left"*"| 1 | default,Open,open,See what takes space" ]] || fail "the words: $line"
    press 4
    ended "after the button"
    [[ $(tail -n 1 "$out/opened.log") == "baobab $disk"* ]] || fail "button: $(tail -n 1 "$out/opened.log")"
    quiet "still nearly full"
    untouched "nearly full" "$before" "$disk" "$XDG_CONFIG_HOME"
    leave 25
    quiet "a little room"
    leave 6
    quiet "full again, but room was never made"
    rm "$disk/filler"
    quiet "room made"
    leave 6
    told "full anew" 5
    away
    leave 1
    before=$(snapshot "$disk" "$XDG_CONFIG_HOME")
    told "almost full" 6
    [[ $(said | tail -n 1) == "Your disk is almost full | "* ]] || fail "stronger: $(said | tail -n 1)"
    away
    quiet "almost full, said"
    untouched "almost full" "$before" "$disk" "$XDG_CONFIG_HOME"
    pass "nearly full: once, not again, and again after room was made; nothing is deleted"

    # While one notice is up, a new trouble is still told.
    rm "$disk/filler"
    export NEXUS_DISKS_BOOT_ID=third
    mock set System SmartFailing=true
    told "failing, and watching on" 7 NEXUS_DISKS_AGAIN=1
    leave 6
    expect "full while a notice is up" 8 count
    away
    mock set System SmartFailing=false
    export HOME=$home
    rm "$disk/filler"
else
    echo "SKIP [$name]: no loop device for a small file system here (room is not tried)"
    disk_skipped=1
fi

# --- As the desktop shows it ------------------------------------------------
kill $counter
wait $counter 2>/dev/null || true
export NEXUS_DISKS_BOOT_ID=pictures
rm -rf "$XDG_STATE_HOME"
mock set System SmartFailing=true
start_comp a
start_shell
seen=$HOME
if [[ -z ${disk_skipped:-} ]]; then
    leave 6
    seen=$disk
fi
env WAYLAND_DISPLAY="$sock" HOME="$seen" PATH="$XDG_RUNTIME_DIR/stubs:$PATH" "$bin/nexus-disks" >>"$out/disks.log" 2>&1 &
pid=$!
sleep 2.5
shot notices
kill -0 $pid || fail "no notice stayed: $(cat "$out/disks.log")"
away
kill "$shell_pid"
wait "$shell_pid" 2>/dev/null || true

# Files: a failing, a healthy and an unknown disk, on the page the button opens.
mock drive Photos "Seagate Barracuda" 2000 sdb1 - ata
mock set Photos SmartFailing=true
mock set System SmartFailing=false
dbg() {
    python3 -c 'import socket,os,sys
s=socket.socket(socket.AF_UNIX); s.connect(os.environ["NEXUS_FILES_DEBUG"]); s.sendall((sys.argv[1]+"\n").encode())
sys.stdout.write(s.makefile().read())' "$1"
}
st() {
    dbg state | python3 -c 'import json,sys
s=json.load(sys.stdin); a=s["windows"][-1]["app"]
print(eval(sys.argv[1]))' "$1"
}
for look in true false; do
    printf '[appearance]\ndark = %s\n' "$look" >"$conf"
    env WAYLAND_DISPLAY="$sock" "$bin/nexus-files" --disks >>"$out/files.log" 2>&1 &
    app=$!
    for _ in $(seq 100); do dbg state >/dev/null 2>&1 && break; sleep 0.1; done
    expect "--disks opens the Disks page" disks st 'a["place"]'
    expect "the health lines" "Fast=Healthy, 41 °C;Old=;Photos=Failing: copy your files to another disk;System=Healthy, 34 °C" \
        st '";".join(n+"="+dict(a["health"]).get(n,"") for n in ["Fast","Old","Photos","System"])'
    sleep 1
    shot "disks-page-dark-$look"
    # A change is shown by itself.
    if [[ $look == true ]]; then
        mock set Photos SmartFailing=false
        expect "the page follows" "Healthy, 34 °C" st 'dict(a["health"])["Photos"]'
        mock set Photos SmartFailing=true
    fi
    kill $app
    wait $app 2>/dev/null || true
    rm -f "$NEXUS_FILES_DEBUG"
done
! grep -q panicked "$out/files.log" "$out/disks.log" || fail "a panic was logged"
stop_comp
pass "disk-warnings"
