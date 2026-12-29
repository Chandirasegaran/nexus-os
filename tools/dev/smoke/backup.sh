# Settings > Backup with the real restic and keyring: a disk is chosen, a
# password set, a backup made and looked into, a lost file brought back, and
# what is said when the disk is gone or a run is stopped.
# Needs root and loop devices for the disk; without them it says SKIP.
source "$(dirname "$0")/lib.sh"
source "$(dirname "$0")/settings.bash"
command -v restic >/dev/null || { echo "SKIP [$name]: restic is not in this image"; exit 0; }
command -v gnome-keyring-daemon >/dev/null && command -v secret-tool >/dev/null ||
    { echo "SKIP [$name]: gnome-keyring or secret-tool is not in this image"; exit 0; }
# A Python that has the D-Bus mock.
mock=""
for p in python3 /usr/bin/python3 /usr/bin/python3.12; do
    "$p" -c 'import dbusmock, dbus' 2>/dev/null && { mock=$p; break; }
done
[[ -n $mock ]] || { echo "SKIP [$name]: python3-dbusmock is not in this image"; exit 0; }

# The disk: a small ext4 in memory, mounted as a stick would be.
disk="$XDG_RUNTIME_DIR/disk"
stick="$disk/media/STICK"
mkdir -p "$disk"
undisk() {
    kill $(jobs -p) 2>/dev/null || true
    umount -l "$stick" 2>/dev/null || true
    umount -l "$disk" 2>/dev/null || true
}
trap undisk EXIT
if ! { mount -t tmpfs -o size=200m nxbk "$disk" && mkdir -p "$stick" &&
    truncate -s 160M "$disk/img" && mkfs.ext4 -q -m 0 -L STICK "$disk/img" &&
    mount -o loop "$disk/img" "$stick"; } 2>"$out/mount.log"; then
    echo "SKIP [$name]: no loop disk here (needs root): $(cat "$out/mount.log")"
    exit 0
fi
device=$(findmnt -n -o SOURCE "$stick")
export NEXUS_BY_UUID="$XDG_RUNTIME_DIR/by-uuid"
mkdir -p "$NEXUS_BY_UUID"
ln -s "$device" "$NEXUS_BY_UUID/5747-b1ce"

# UDisks2 as far as Settings asks it: the system's disk and the stick.
export DBUS_SYSTEM_BUS_ADDRESS="unix:path=$XDG_RUNTIME_DIR/system-bus"
dbus-daemon --session --address="$DBUS_SYSTEM_BUS_ADDRESS" --nofork --nopidfile >"$out/system-bus.log" 2>&1 &
for _ in $(seq 50); do [[ -S $XDG_RUNTIME_DIR/system-bus ]] && break; sleep 0.1; done
"$mock" -m dbusmock --system -m org.freedesktop.UDisks2 /org/freedesktop/UDisks2 \
    org.freedesktop.DBus.ObjectManager >"$out/udisks.log" 2>&1 &
"$mock" - "$stick" >"$out/udisks-add.log" 2>&1 <<'PY' || fail "the udisks mock: $(cat "$out/udisks-add.log")"
import dbus, sys, time
bus = dbus.SystemBus()
for _ in range(100):
    if bus.name_has_owner('org.freedesktop.UDisks2'):
        break
    time.sleep(0.05)
top = dbus.Interface(bus.get_object('org.freedesktop.UDisks2', '/org/freedesktop/UDisks2'), 'org.freedesktop.DBus.Mock')
def add(name, drive, uuid, label, size, at):
    path = '/org/freedesktop/UDisks2/block_devices/' + name
    top.AddObject(path, 'org.freedesktop.UDisks2.Block', {
        'Drive': dbus.ObjectPath('/org/freedesktop/UDisks2/drives/' + drive),
        'IdUUID': uuid, 'IdLabel': label, 'Size': dbus.UInt64(size), 'HintIgnore': False,
    }, dbus.Array([], signature='(ssss)'))
    points = dbus.Array([dbus.ByteArray(at.encode() + b'\0')], signature='ay')
    mock = dbus.Interface(bus.get_object('org.freedesktop.UDisks2', path), 'org.freedesktop.DBus.Mock')
    mock.AddProperties('org.freedesktop.UDisks2.Filesystem', {'MountPoints': points})
add('sda2', 'system', 'aaaa-root', '', 500_000_000_000, '/')
add('sdb1', 'usb', '5747-b1ce', 'STICK', 64_000_000_000, sys.argv[1])
PY

# The person's keyring, open as after signing in.
printf 'login-pw' | gnome-keyring-daemon --unlock --components=secrets >"$out/keyring.log" 2>&1 ||
    fail "no keyring: $(cat "$out/keyring.log")"

# restic waits a moment before a backup, so that the page can be seen running.
mkdir -p "$XDG_RUNTIME_DIR/bin"
real=$(command -v restic)
cat >"$XDG_RUNTIME_DIR/bin/restic" <<SH
#!/bin/sh
case "\$*" in *" backup "*) [ -e "$XDG_RUNTIME_DIR/slow" ] && exec sleep 30;; esac
exec "$real" "\$@"
SH
chmod +x "$XDG_RUNTIME_DIR/bin/restic"
export PATH="$XDG_RUNTIME_DIR/bin:$bin:$PATH"

mkdir -p "$HOME/Documents/Letters" "$HOME/Pictures" "$HOME/Music"
echo "Dear Asha" >"$HOME/Documents/Letters/to Asha.txt"
echo "milk, rice" >"$HOME/Documents/shopping list.txt"
echo "வணக்கம்" >"$HOME/Documents/தமிழ்.txt"
head -c 3M /dev/urandom >"$HOME/Pictures/holiday.jpg"

printf '[appearance]\ndark = true\n' >"$conf"
start_comp
start --page backup
state="$XDG_STATE_HOME/nexus/backup.json"
set_up="$XDG_CONFIG_HOME/nexus/backup.toml"
said() { python3 -c 'import json,sys; v=json.load(open(sys.argv[1])); print(v[sys.argv[2]])' "$state" "$1"; }
sheet() { st 'a["sheet"]["title"] if a["sheet"] else ""'; }

is "the page" backup 'a["page"]'
is "nothing yet" "No backup yet" 'a["headline"]'
is "the stick is offered, the system disk is not" true '"disk:5747-b1ce" in r and "disk:aaaa-root" not in r'
shot new

# A disk, and a password.
at "disk:5747-b1ce"
expect "asked for a password" "Back up to STICK" sheet
# Slowly: a key that is let go late repeats itself in the field.
slowly() { xdotool type --delay 150 "$1"; sleep 0.6; }
slowly "tulip-harbour"
key Tab
slowly "tulip-harbour"
shot password
key Return
# Making the repository takes restic a moment.
for _ in $(seq 150); do [[ -f $set_up ]] && break; sleep 0.2; done
[[ -f $set_up ]] || { shot failed; fail "not set up: $(dbg state)"; }
for _ in $(seq 150); do [[ -f $state && $(said last_ok) != 0 ]] && break; sleep 0.2; done
[[ $(said last_ok) != 0 ]] || fail "no backup was made: $(cat "$state" "$out/settings.log")"
grep -q tulip "$set_up" "$state" "$out/settings.log" && fail "the password was written down"
[[ $(secret-tool search --all xdg:schema org.nexusos.Backup 2>/dev/null | grep -c tulip) == 1 ]] ||
    fail "the password is not in the keyring"
[[ -f "$stick/NexusOS Backup/$(ls "$stick/NexusOS Backup")/config" ]] || fail "nothing on the stick"
expect "said as done" true st 'a["headline"].startswith("Backed up today, ")'
sleep 1
shot done
grep -q 'keep = "all"' "$set_up" || fail "a new backup does not keep all"
pass "a disk and a password are chosen and the first backup is made"

# Keeping for a shorter time is asked about first.
go backup keep
key Return
sleep 0.5
key Down
key Return
expect "asked before older versions go" "Keep older versions for 1 month?" sheet
sleep 0.8
shot keep
key Escape
sleep 0.3
grep -q 'keep = "all"' "$set_up" || fail "changed without a yes"
pass "removing older versions is asked about, and Escape keeps all"

# A file is lost, and brought back.
lost="$HOME/Documents/shopping list.txt"
rm "$lost"
go backup restore
key Return
expect "the versions" true st '"version" in r'
is "starts with the folders" true '"e:0" in r and r["e:0"]["name"] == "Documents"'
shot versions
go backup e:0
key Return
expect "inside Documents" true st 'any(x["name"]=="shopping list.txt" for x in a["rows"])'
row=$(st '[x["id"] for x in a["rows"] if x["name"]=="shopping list.txt"][0]')
go backup "$row"
key Return
expect "selected" true st '"Where they were" in r["chosen"]["value"]'
sleep 0.5
shot chosen
at chosen
expect "brought back" yes sh -c "test -f '$lost' && echo yes"
[[ $(cat "$lost") == "milk, rice" ]] || fail "not the same: $(cat "$lost")"
expect "said" true st '"note" in r'
sleep 0.5
shot brought-back
pass "a lost file is looked for and brought back"

# A run that takes long: it is seen, and can be stopped.
touch "$XDG_RUNTIME_DIR/slow"
go backup close
key Return
expect "back on the page" true st '"now" in r'
go backup now
key Return
expect "running" true st 'a["headline"].startswith("Backing up")'
sleep 1
shot running
go backup now
key Return
expect "stopped" "The backup was stopped" st 'a["headline"]'
sleep 0.5
shot stopped
rm "$XDG_RUNTIME_DIR/slow"
pass "a running backup is shown and can be stopped"

# The disk is taken out.
umount "$stick"
rm "$NEXUS_BY_UUID/5747-b1ce"
go backup now
key Return
expect "said that it is away" "The backup disk is not there" st 'a["headline"]'
[[ -z $(ls -A "$stick") ]] || fail "something was written into the empty mount folder"
sleep 0.5
shot away
pass "without the disk it is said, and nothing is written"

# What the timer does: a backup that is long overdue is said, once.
"$mock" -m dbusmock --session --template notification_daemon -l "$out/notices.log" >"$out/notify-mock.log" 2>&1 &
for _ in $(seq 100); do
    gdbus call --session -d org.freedesktop.Notifications -o /org/freedesktop/Notifications \
        -m org.freedesktop.DBus.Peer.Ping >/dev/null 2>&1 && break
    sleep 0.1
done
age() { python3 -c 'import json,sys,time; p=sys.argv[1]; v=json.load(open(p)); v["last_ok"]=int(time.time())-20*86400; v["problem"]=None; json.dump(v,open(p,"w"))' "$state"; }
age
"$bin/nexus-backup" run --timer 2>>"$out/timer.log" || fail "the timer's run failed: $(cat "$out/timer.log")"
"$bin/nexus-backup" run --timer 2>>"$out/timer.log" || fail "the second one failed"
[[ $(grep -c 'Your files are not backed up' "$out/notices.log") == 1 ]] || fail "notices: $(cat "$out/notices.log")"
grep -q '20 days ago' "$out/notices.log" || fail "the notice does not say how long"
[[ -z $(ls -A "$stick") ]] || fail "the timer wrote into the empty mount folder"
pass "20 days without a backup is said once; without the disk nothing is written"

# In light mode.
quit
printf '[appearance]\ndark = false\n' >"$conf"
start --page backup
sleep 2
shot light-away
mount -o loop "$disk/img" "$stick"
ln -s "$(findmnt -n -o SOURCE "$stick")" "$NEXUS_BY_UUID/5747-b1ce"
before=$(said last_ok)
"$bin/nexus-backup" run --timer 2>>"$out/timer.log" || fail "the timer's run failed: $(cat "$out/timer.log")"
(($(said last_ok) > before + 86400)) || fail "a due backup was not made by the timer: $(cat "$state")"
pass "with the disk back, the timer makes the backup that is due"
go backup now
key Return
expect "made again" true st 'a["headline"].startswith("Backed up today, ")'
sleep 1
shot light-done
go backup whole-home
sleep 0.5
shot light-what
go backup stop-using
sleep 0.5
shot light-where
key Return
expect "asked" "Stop using this backup?" sheet
sleep 0.8
shot light-stop
key Return
expect "not set up any more" "No backup yet" st 'a["headline"]'
[[ -d "$stick/NexusOS Backup" ]] || fail "the backup was removed from the disk"
expect "the old one is offered" true st '"found:0" in r'
sleep 1
shot light-new
pass "light mode; stopping keeps what is on the disk, and offers it again"

# The same backup taken up again, as on a new computer.
go backup found:0
key Return
expect "asked for its password" true st 'a["sheet"]["title"].startswith("Use the backup of ")'
slowly "tulip-harbour"
key Return
expect "in use again" true sh -c "grep -q 'plan = \"manual\"' '$set_up' && echo true"
sleep 1
is "nothing was copied by that" "Not backed up yet" 'a["headline"]'
shot light-adopted
pass "an existing backup is used with its password"

# The keyring has lost it: said, and given again.
secret-tool clear xdg:schema org.nexusos.Backup
go backup now
key Return
expect "said" "The backup needs its password" st 'a["headline"]'
go backup password-give
key Return
expect "asked" "The backup's password" sheet
slowly "tulip-harbour"
key Return
expect "kept again" true st '"password-give" not in r and "now" in r'
go backup now
key Return
expect "and it works" true st 'a["headline"].startswith("Backed up today, ")'
sleep 1
shot light-password
pass "a password the keyring lost is asked for and kept"

# Nothing is drawn while nothing changes.
sleep 4
last=$(grep -o 'frames/s=[0-9]*' "$log" | tail -n 1)
[[ $last == frames/s=0 ]] || fail "still drawing when idle: $last"
alive "after all"
quit
stop_comp
