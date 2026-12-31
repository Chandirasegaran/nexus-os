# Settings > Update, restore points: shown with their size, asked about before
# anything happens, gone where they cannot work, light and dark. The app service
# and logind are stand-ins: nothing here touches a system (the engine has
# tools/dev/restore-fs.sh, going back tools/iso/restore-test.sh and
# restore-mini.sh).
source "$(dirname "$0")/lib.sh"
python3 -c 'import dbusmock' 2>/dev/null || { echo "SKIP [$name]: no python3-dbusmock"; exit 0; }

export DBUS_SYSTEM_BUS_ADDRESS="unix:path=$XDG_RUNTIME_DIR/system-bus"
dbus-daemon --session --address="$DBUS_SYSTEM_BUS_ADDRESS" --nofork --nopidfile >"$out/system-bus.log" 2>&1 &
for _ in $(seq 50); do [[ -S $XDG_RUNTIME_DIR/system-bus ]] && break; sleep 0.1; done
python3 -m dbusmock --system org.nexusos.Apps1 /org/nexusos/Apps1 org.nexusos.Apps1 >"$out/appd.log" 2>&1 &
python3 -m dbusmock --system org.freedesktop.login1 /org/freedesktop/login1 org.freedesktop.login1.Manager >"$out/logind.log" 2>&1 &

mock() { # service path method in out code
    gdbus call --system -d "$1" -o "$2" -m org.freedesktop.DBus.Mock.AddMethod "$1" "$3" "$4" "$5" "$6" >/dev/null
}
apps() { mock org.nexusos.Apps1 /org/nexusos/Apps1 "$@"; }
for _ in $(seq 100); do
    gdbus introspect --system -d org.nexusos.Apps1 -o /org/nexusos/Apps1 >/dev/null 2>&1 &&
        gdbus introspect --system -d org.freedesktop.login1 -o /org/freedesktop/login1 >/dev/null 2>&1 && break
    sleep 0.1
done

now=$(date +%s)
two() {
    printf '{"busy":false,"repaired":"","restart_needed":false,"undo":[],"restore":{"supported":true,"failed":"","points":[
{"id":1,"version":"0.1.1","when":%s,"used":1180000000,"back":true,"forward":false,"suggest_removal":true},
{"id":2,"version":"0.1.2","when":%s,"used":640000000,"back":true,"forward":false,"suggest_removal":false}]}}' \
        $((now - 40 * 86400)) $((now - 2 * 86400)) | tr -d '\n'
}
status() { apps Status '' s "ret = '''$1'''"; }
status "$(two)"
apps Check b s "ret = '{\"when\": $(date +%s), \"ours\": \"Fine\", \"others\": null}'"
apps RepairSeen '' '' ''
apps RestoreRemove u '' ''
apps RestoreGo ub '' ''
apps RestoreMake '' '' ''
gdbus call --system -d org.freedesktop.login1 -o /org/freedesktop/login1 -m org.freedesktop.DBus.Mock.AddMethod \
    org.freedesktop.login1.Manager Reboot b '' '' >/dev/null
# The calls the stand-ins got.
called() { cat "$out/appd.log" "$out/logind.log"; }

source "$(dirname "$0")/settings.bash"
# The page first asks apt what there is, which can take a while.
page() {
    start --page update
    for _ in $(seq 1200); do [[ $(st '"options and history" if "channel" in r else ""') ]] && break; sleep 0.2; done
    sleep 0.5
}

for theme in light dark; do
    printf '[appearance]\ndark = %s\n' "$([[ $theme == dark ]] && echo true || echo false)" >"$conf"
    start_comp "$theme"
    page
    # Onto the older point: the button to make one is off while two are kept.
    go update point:1
    is "two points and the button" true '{"point:1","point:2","make-point"} <= set(r)'
    is "no error on the page" true '"not work" not in r["state"]["name"]'
    is "the newer first" true '[i for i in r if i.startswith("point:")] == ["point:2","point:1"]'
    is "named by version and day" true 'r["point:2"]["name"].startswith("Restore point: NexusOS 0.1.2, ")'
    sleep 0.3
    shot "points-$theme"

    # "Go back" asks first. It is the left one of the two buttons.
    go update point:2
    key Return
    sleep 0.5
    shot "ask-$theme"
    is "says what will happen" true '"point:2:ask" in r'
    ! called | grep -q RestoreGo || fail "went back on the first press"
    pass "$theme: restore points shown; Go back asks first"
    quit
    stop_comp
done

start_comp again
page
go update point:2
key Return
sleep 0.3
key Return
for _ in $(seq 50); do called | grep -q 'Reboot' && break; sleep 0.1; done
called | grep -qE 'RestoreGo 2 (true|True)' || fail "the second press did not ask to go back: $(called)"
called | grep -q 'Reboot' || fail "no restart after it"
pass "the second press asks the service and restarts"
quit

status '{"busy":false,"repaired":"","restart_needed":false,"undo":[],"restore":{"supported":false,"points":[],"failed":""}}'
page
is "nothing where it cannot work" true 'not any(i.startswith(("point","make-point")) for i in r)'
shot unsupported
pass "hidden where there can be no restore point"
quit
alive "after all"
stop_comp
