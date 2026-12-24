#!/usr/bin/env bash
# Printing with a real cupsd and ippeveprinter: a printer is found, added and
# managed in Settings; programs print and save a PDF through the portal and our
# print window. Needs cups, cups-ipp-utils, avahi-daemon and xdg-desktop-portal.
source "$(dirname "$0")/lib.sh"

xdp=/usr/libexec/xdg-desktop-portal
if [[ ! -x /usr/sbin/cupsd || ! -x $xdp ]] || ! command -v ippeveprinter avahi-daemon >/dev/null; then
    echo "SKIP [$name]: no cupsd, ippeveprinter, avahi or portal in this image"
    exit 0
fi
source "$(dirname "$0")/settings.bash"

# A "system" bus of our own, with Avahi on it (ippeveprinter asks for it).
export DBUS_SYSTEM_BUS_ADDRESS
DBUS_SYSTEM_BUS_ADDRESS=$(dbus-daemon --session --fork --print-address)
mkdir -p /run/avahi-daemon
avahi-daemon --no-drop-root --no-chroot >"$out/avahi.log" 2>&1 &

cups=$(mktemp -d /tmp/nx-cups.XXXXXX)
chmod 755 "$cups"
mkdir -p "$cups"/{root,spool/tmp,cache,state,printed}
port=$((20000 + RANDOM % 20000))
export NEXUS_CUPS_SOCKET="$cups/cups.sock"
cp -a /usr/lib/cups "$cups/lib"
# CUPS leaves out printers of this very computer, so what is "found on the
# network" comes from a stand-in for its DNS-SD program.
printf '#!/bin/sh\necho '\''network ipp://localhost:%s/ipp/print "Test printer" "Test printer" "MFG:Test;MDL:Printer;"'\''\n' "$port" >"$cups/lib/backend/dnssd"
chmod 755 "$cups/lib/backend/dnssd"
printf 'Listen %s\nBrowsing No\nLogLevel debug\n<Location />\n  Order allow,deny\n  Allow all\n</Location>\n' "$NEXUS_CUPS_SOCKET" >"$cups/root/cupsd.conf"
printf 'ServerRoot %s\nRequestRoot %s\nTempDir %s\nCacheDir %s\nStateDir %s\nServerBin %s\nErrorLog %s\nAccessLog %s\nPageLog %s\nSystemGroup root\n' \
    "$cups/root" "$cups/spool" "$cups/spool/tmp" "$cups/cache" "$cups/state" "$cups/lib" \
    "$out/cupsd.log" "$cups/access_log" "$cups/page_log" >"$cups/root/cups-files.conf"
# A copy: a host's AppArmor rules for cupsd reach into rootless containers.
cp /usr/sbin/cupsd "$cups/cupsd"
"$cups/cupsd" -f -c "$cups/root/cupsd.conf" -s "$cups/root/cups-files.conf" >"$out/cupsd.out" 2>&1 &
sleep 0.5
ippeveprinter -s 600,600 -k -f application/pdf,image/pwg-raster,image/urf,image/jpeg -d "$cups/printed" \
    -p "$port" "Test printer" >"$out/printer.log" 2>&1 &

printed() { find "$cups/printed" -type f | wc -l; }
# arrived N: wait until the printer has more than N documents.
arrived() {
    for _ in $(seq 150); do
        (($(printed) > $1)) && return 0
        sleep 0.1
    done
    fail "nothing reached the printer"
}

start_comp a
theme() { printf '[appearance]\ndark = %s\n' "$1" >"$conf"; }
theme true

# 1. Settings: find, add, set, pause, queue, cancel, remove.
printf '{"width":1000,"height":760}' >"$XDG_DATA_HOME/nexus/settings-window.json"
start --page printers
is "nothing added yet" true '"printers-none" in r'
go printers printer-add
key Return
is "the printer is found" true '"found:0" in r'
go printers found:0
key Return
is "added" true '"printer:Test_printer" in r'
is "default already" false '"printer-default" in r'
is "ink or a word about it" true '"ink" in r or "ink:0" in r'
sleep 1
shot settings-dark
go printers printer-do
key Right Return
is "paused" Paused 'r["printer-state"]["value"]'
go printers printer-do
key Left Return
is "the test page waits" true 'any(i.startswith("job:") for i in r)'
sleep 1
shot settings-queue
job=$(st 'next(i for i in r if i.startswith("job:"))')
go printers "$job"
key Return
is "cancelled" false 'any(i.startswith("job:") for i in r)'
go printers printer-do
key Right Return
is "printing again" Ready 'r["printer-state"]["value"]'
before=$(printed)
go printers printer-do
key Left Return
arrived "$before"
pass "Settings: found, added, paused, a job cancelled, a test page printed"

# By address, and removed again.
go printers printer-add
key Right Return
is "asks for the address" true 'a["sheet"] is not None'
text_in "localhost:$port"
key Return
is "added by address" true '"printer:localhost_'"$port"'" in r'
at "printer:localhost_$port"
is "it is shown" true '"printer-default" in r'
go printers printer-remove
key Return
is "asks first" true 'a["sheet"] is not None'
key Return
is "removed" false '"printer:localhost_'"$port"'" in r'
quit
pass "Settings: added by address and removed"

# Light, and a small window.
theme false
printf '{"width":640,"height":440}' >"$XDG_DATA_HOME/nexus/settings-window.json"
start --page printers
sleep 1.5
shot settings-light-small
quit
theme true

# 2. The portal, as Firefox and GTK programs use it.
data="$root/crates/nexus-portal/data"
mkdir -p "$XDG_RUNTIME_DIR/portals"
cp "$data/nexus.portal" "$data/nexusos-portals.conf" "$XDG_RUNTIME_DIR/portals/"
export XDG_CURRENT_DESKTOP=NexusOS XDG_DESKTOP_PORTAL_DIR="$XDG_RUNTIME_DIR/portals"
export NEXUS_PORTAL_PRINT_DEBUG="$XDG_RUNTIME_DIR/print-debug.sock"
export NEXUS_PORTAL_FILES_DEBUG="$XDG_RUNTIME_DIR/picker-debug.sock"
# Something above may have had D-Bus start the portal with no configuration:
# ours replaces it.
env WAYLAND_DISPLAY="$sock" "$bin/nexus-portal" >"$out/portal.log" 2>&1 &
env WAYLAND_DISPLAY="$sock" "$xdp" -r -v >"$out/xdp.log" 2>&1 &
for _ in $(seq 300); do
    gdbus introspect --session -d org.freedesktop.portal.Desktop -o /org/freedesktop/portal/desktop 2>/dev/null |
        grep -q org.freedesktop.portal.Print && break
    sleep 0.1
done

pw() { # EXPRESSION over `a`, the print window's state
    python3 -c 'import socket,os,sys,json
s=socket.socket(socket.AF_UNIX); s.connect(os.environ["NEXUS_PORTAL_PRINT_DEBUG"]); s.sendall(b"state\n")
a=json.loads(s.makefile().read())["windows"][-1]["app"]
v=eval(sys.argv[1])
print(str(v).lower() if isinstance(v,bool) else "" if v is None else v)' "$1"
}
window_up() {
    for _ in $(seq 100); do [[ $(pw 'a["ready"]' 2>/dev/null) == true ]] && break; sleep 0.1; done
    [[ $(pw 'a["ready"]') == true ]] || fail "no print window"
    sleep 0.8
}
window_gone() {
    for _ in $(seq 100); do pw 1 >/dev/null 2>&1 || return 0; sleep 0.1; done
    fail "the print window stayed"
}
# to N: the keyboard on the print window's control N.
to() {
    for _ in $(seq 20); do
        [[ $(pw 'a["focus"]') == "$1" ]] && return 0
        key Tab
    done
    fail "cannot reach control $1"
}
confirm() { to $(($(pw 'a["controls"]') - 1)); key Return; }

# Three pages.
printf '%%PDF-1.4\n1 0 obj<</Type/Catalog/Pages 2 0 R>>endobj\n2 0 obj<</Type/Pages/Kids[3 0 R 4 0 R 5 0 R]/Count 3>>endobj\n3 0 obj<</Type/Page/Parent 2 0 R/MediaBox[0 0 595 842]>>endobj\n4 0 obj<</Type/Page/Parent 2 0 R/MediaBox[0 0 595 842]>>endobj\n5 0 obj<</Type/Page/Parent 2 0 R/MediaBox[0 0 595 842]>>endobj\ntrailer<</Root 1 0 R>>\n%%%%EOF\n' >"$out/report.pdf"
# The options CUPS started the newest job with, once there are more than N.
jobs_started() { grep -c '\] argv\[5\]=' "$out/cupsd.log" || true; }
job_options() {
    for _ in $(seq 150); do
        (($(jobs_started) > $1)) && break
        sleep 0.1
    done
    (($(jobs_started) > $1)) || fail "no job was started" >&2
    # 4 is the number of copies, 5 the other options.
    grep '\] argv\[[45]\]=' "$out/cupsd.log" | tail -n 2
}
# Choose "Some" pages and type which: the keyboard goes to the field.
some_pages() {
    to 4
    key Return
    sleep 0.4
    text_in "2-3"
    expect "pages typed" 2-3 pw 'a["pages"]'
}
client_run() { # name mode
    python3 "$root/tools/dev/smoke/print_client.py" "$2" "$out/report.pdf" >"$out/$1.log" 2>&1 &
}

# Two copies and two pages, chosen before the program draws.
before=$(printed)
started=$(jobs_started)
client_run one prepared
window_up
expect "the printer is chosen" Test_printer pw 'a["printer"]'
python3 -c 'import socket,os,json
s=socket.socket(socket.AF_UNIX); s.connect(os.environ["NEXUS_PORTAL_PRINT_DEBUG"]); s.sendall(b"stats\n")
s=json.loads(s.makefile().read()); print("   print window: first frame", s.get("first_draw_ms"), "ms, PSS", s.get("pss_kb", 0)//1024, "MB")'
to 2
key Return
expect "two copies" 2 pw 'a["copies"]'
some_pages
shot print-dark
key Return
wait_for "$out/one.log" '^printed 0$'
grep -qx "setting n-copies 2" "$out/one.log" || fail "settings: $(cat "$out/one.log")"
grep -qx "setting printer Test_printer" "$out/one.log" || fail "no printer in the settings"
grep -qx "setting page-ranges 1-2" "$out/one.log" || fail "no pages in the settings"
arrived "$before"
options=$(job_options "$started")
[[ $options == *'argv[4]="2"'* ]] || fail "copies: $options"
[[ $options != *page-ranges* ]] || fail "pages picked twice: $options"
pass "portal: PreparePrint and Print reach the printer, pages left to the program"

# Print alone: the document is drawn already, so CUPS picks the pages.
started=$(jobs_started)
client_run alone direct
window_up
some_pages
key Return
wait_for "$out/alone.log" '^printed 0$'
options=$(job_options "$started")
[[ $options == *page-ranges=2-3* ]] || fail "pages not passed on: $options"
pass "portal: Print alone passes the pages to CUPS"

# Escape cancels, and nothing is printed.
client_run no prepared
window_up
key Escape
wait_for "$out/no.log" '^prepared 1$'
window_gone
pass "portal: cancelled"

# Save as PDF, in light and in a small window.
theme false
printf '{"width":440,"height":400}' >"$XDG_DATA_HOME/nexus/portal-print-window.json"
client_run pdf direct
window_up
shot print-light-small
to 0
key Return
sleep 0.5
# The last entry of the printers' menu.
key Up Return
expect "PDF chosen" "" pw 'a["printer"]'
sleep 0.5
shot print-pdf-light
confirm
for _ in $(seq 100); do [[ $(msg windows) == *"Save as PDF"* ]] && break; sleep 0.1; done
sleep 1.5
shot save-pdf
key Return
wait_for "$out/pdf.log" '^printed 0$'
saved_pdf=$(find "$HOME" -name 'A report.pdf' | head -n 1)
[[ -n $saved_pdf ]] || fail "no PDF was saved"
cmp -s "$saved_pdf" "$out/report.pdf" || fail "the PDF differs"
pass "portal: saved as PDF"
theme true
rm -f "$XDG_DATA_HOME/nexus/portal-print-window.json"

# 3. Our own programs: Ctrl+P opens the same window.
own() { # title program argument
    env WAYLAND_DISPLAY="$sock" "$bin/$2" --standalone "$3" >"$out/$2.log" 2>&1 &
    local pid=$!
    sleep 2.5
    local before
    before=$(printed)
    key ctrl+p
    window_up
    shot "print-from-$2"
    confirm
    window_gone
    arrived "$before"
    kill "$pid" 2>/dev/null || true
    wait "$pid" 2>/dev/null || true
    pass "$1 prints with Ctrl+P through the print window"
}
printf 'Hello\nவணக்கம்\n' >"$out/note.txt"
if [[ -x $bin/nexus-edit ]]; then own "the text editor" nexus-edit "$out/note.txt"; fi
if [[ -x $bin/nexus-photos ]]; then
    convert -size 400x300 gradient:red-blue "$out/picture.png"
    own "Photos" nexus-photos "$out/picture.png"
fi

! grep -q panicked "$out"/*.log || fail "a panic was logged"
stop_comp
rm -rf "$cups"
