#!/usr/bin/env bash
# Face unlock in Settings, light and dark, and its PAM module: refusals first.
# The camera and the model are made up; polkit, nexus-authd and PAM are real.
# accounts
source "$(dirname "$0")/lib.sh"
source "$(dirname "$0")/face.bash"
source "$(dirname "$0")/settings.bash"

pam_face() { # service typed: YES or NO
    timeout 40 python3 -I "$root/tools/dev/smoke/pam_ask.py" "$1" asha "$2" 2>>"$out/pam.log"
}
mark=$'\002'

# Nothing learned: no.
[[ $(pam_face nexus-lock-face "") == NO ]] || fail "a face nobody set up"
[[ $(used asha) == ok ]] || fail "the password was not recorded"
learn asha asha || fail "learning"
[[ $(stat -c %a "$face/state/4242") == 600 ]] || fail "face data is readable by others"
! find "$face" -name '*.png' -o -name '*.pgm' -o -name '*.raw' | grep . || fail "a picture was saved"
scene bala
[[ $(pam_face nexus-lock-face "") == NO ]] || fail "another person"
scene asha photo
[[ $(pam_face nexus-lock-face "") == NO ]] || fail "a photo"
scene asha
[[ $(pam_face nexus-lock-face "") == YES ]] || fail "the right face"
pass "the lock screen's PAM service: another person and a photo refused, the face accepted"

# Administrator actions: off until allowed, then only for the mark.
[[ $(pam_face polkit-1 "$mark") == NO ]] || fail "face for an administrator action while off"
rm "$allow"
[[ $(setpriv --reuid=4242 --regid=4242 --clear-groups bash -c "$(declare -f ask_face); ask_face admin asha 1") == denied ]] ||
    fail "allowed for administrator actions without the password"
: >"$allow"
[[ $(setpriv --reuid=4242 --regid=4242 --clear-groups bash -c "$(declare -f ask_face); ask_face admin asha 1") == ok ]] ||
    fail "not allowed with the password"
[[ $(pam_face polkit-1 "$mark") == YES ]] || fail "face for an administrator action once allowed"
[[ $(pam_face polkit-1 wrong-password) == NO ]] || fail "a wrong password passed"
[[ $(pam_face polkit-1 "$pw") == YES ]] || fail "the password"
[[ $(setpriv --reuid=4242 --regid=4242 --clear-groups bash -c "$(declare -f ask_face); ask_face verify asha admin") == denied ]] ||
    fail "a program of the user asked as the password window"
[[ $(setpriv --reuid=4242 --regid=4242 --clear-groups bash -c "$(declare -f ask_face); ask_face verify root unlock") == denied ]] ||
    fail "one user asked about another"
! grep -l pam_nexus_face "$root"/distro/overlay/etc/pam.d/{sudo,login,sshd,su} 2>/dev/null || fail "face in sudo or a console"
pass "administrator actions only when switched on, with the password, and only for its button"

# Three failures, then the password only; a dead service never locks out.
scene bala
for _ in 1 2 3; do [[ $(pam_face nexus-lock-face "") == NO ]] || fail "another person"; done
scene asha
[[ $(pam_face nexus-lock-face "") == NO ]] || fail "a fourth try"
[[ $(used asha) == ok ]] || fail "the password was not recorded"
[[ $(pam_face nexus-lock-face "") == YES ]] || fail "after the password"
kill "$faced"
wait "$faced" 2>/dev/null || true
[[ $(pam_face nexus-lock-face "") == NO ]] || fail "yes with the service gone"
[[ $(pam_face polkit-1 "$mark") == NO ]] || fail "admin yes with the service gone"
[[ $(pam_face polkit-1 "$pw") == YES ]] || fail "the password with the face service gone"
[[ $(pam_face nexus-lock "$pw") == YES ]] || fail "the lock screen password with the face service gone"
rm /usr/lib/x86_64-linux-gnu/security/pam_nexus_face.so
[[ $(pam_face nexus-lock-face "") == NO ]] || fail "yes without the module"
[[ $(pam_face polkit-1 "$pw") == YES ]] || fail "the password without the module"
install -m 644 "$release/libpam_nexus_face.so" /usr/lib/x86_64-linux-gnu/security/pam_nexus_face.so
pass "three failures leave the password; without service or module nobody is locked out or let in"
rm -rf "$face/state"
standin

# Settings, as the user, in the compositor of the test.
theirs=/tmp/face-settings
export NEXUS_SETTINGS_DEBUG=$theirs/debug.sock
face_hint() { st '(a["sheet"] or {}).get("hint")'; }
for look in dark light; do
    rm -rf "$theirs" "$face/state/4242"
    mkdir -p "$theirs/config/nexus" "$theirs/data"
    printf '[appearance]\ndark = %s\n' "$([[ $look == dark ]] && echo true || echo false)" >"$theirs/config/nexus/settings.toml"
    cp "$bin/nexus-settings" "$theirs/"
    chown -R asha "$theirs"
    chmod 755 "$theirs"
    start_comp "$look"
    chmod o+rx "$XDG_RUNTIME_DIR" "$XDG_RUNTIME_DIR/$sock"
    chmod o+w "$XDG_RUNTIME_DIR/$sock"
    setpriv --reuid=4242 --regid=4242 --clear-groups env HOME="$theirs" XDG_CONFIG_HOME="$theirs/config" \
        XDG_DATA_HOME="$theirs/data" XDG_STATE_HOME="$theirs/state" \
        WAYLAND_DISPLAY="$XDG_RUNTIME_DIR/$sock" XDG_RUNTIME_DIR="$theirs" "$theirs/nexus-settings" \
        >"$out/settings-$look.log" 2>&1 &
    app=$!
    expect "the window" home st 'a["page"]'
    sleep 0.5
    click 225 423 # Accounts, in the side bar
    expect "Accounts" accounts st 'a["page"]'
    sleep 0.4
    shot "$look-a-accounts"
    at page:signin
    expect "offers face unlock" "Set up" st "r['face']['value']"
    sleep 0.4
    shot "$look-b-before"
    # Without the password nothing starts.
    rm "$allow"
    scene asha
    at face
    expect "no password, no set-up" "The password was not given." st '(a["sheet"] or {}).get("words")'
    [[ ! -e $face/state/4242 ]] || fail "learned without the password"
    sleep 0.4
    shot "$look-0-refused"
    key Escape
    : >"$allow"
    expect "closed" true st 'a["sheet"] is None'
    : >"$bus/hold"
    at face
    expect "waits for the password" "Give your password in the password window." st '(a["sheet"] or {}).get("words")'
    sleep 0.4
    shot "$look-c-password"
    rm "$bus/hold"
    expect "welcome" "Set up face unlock" st '(a["sheet"] or {}).get("title")'
    [[ ! -e $face/camera ]] || fail "the camera opened before Get started"
    sleep 0.4
    shot "$look-1-welcome"
    # First the choice of a camera, which shows what each sees and learns nothing.
    # The ordinary one is listed and cannot be taken.
    scene asha far
    click 775 448 # Get started
    expect "the cameras" 2 st 'len((a["sheet"] or {}).get("cameras", []))'
    expect "tried: too far" "Come closer" face_hint
    expect "a picture to try with" true st '(a["sheet"] or {}).get("picture")'
    sleep 0.3
    shot "$look-h-choose"
    scene asha
    expect "tried: found" "This camera sees you well" face_hint
    [[ ! -e $face/state/4242 ]] || fail "learned while only trying the camera"
    scene asha far
    key Return # Use this camera
    expect "learning" "Learning your face" st '(a["sheet"] or {}).get("title")'
    expect "a hint" "Come closer" face_hint
    expect "a live picture" true st '(a["sheet"] or {}).get("picture")'
    sleep 0.3
    shot "$look-2-closer"
    scene asha
    expect "learns" true st '(a["sheet"] or {}).get("percent", 0) >= 30'
    shot "$look-3-learning"
    expect "turn left" "Turn your head a little to the left" face_hint
    shot "$look-4-left"
    scene asha left
    expect "turn right" "Turn your head a little to the right" face_hint
    shot "$look-d-right"
    scene asha right
    expect "lean back" "Lean back a little" face_hint
    sleep 0.3
    shot "$look-i-lean-back"
    scene asha back
    expect "all set" "All set" st '(a["sheet"] or {}).get("title")'
    scene asha
    sleep 0.4
    shot "$look-5-all-set"
    click 780 432 # Try it now
    expect "tried" "Recognised. That is you." st '(a["sheet"] or {}).get("tried")'
    sleep 0.3
    shot "$look-6-tried"
    click 689 432 # Done
    expect "set up" true st '"face-admin" in r'
    value "off for administrator actions at first" off face-admin
    sleep 0.5
    shot "$look-7-rows"
    # Cancel in the middle keeps what was there and nothing new.
    before=$(md5sum <"$face/state/4242")
    # Nothing is drawn while nothing changes.
    sleep 2
    frames=$(stat_of frames)
    sleep 2
    (($(stat_of frames) - frames <= 2)) || fail "frames while idle: $(($(stat_of frames) - frames))"
    # "Improve recognition" is left of "Remove".
    read -r x y < <(st "'%d %d' % (r['face']['x'] - 100, r['face']['y'])")
    scene ""
    click_in "$x" "$y"
    expect "improving" "Learning your face" st '(a["sheet"] or {}).get("title")'
    sleep 0.4
    shot "$look-e-improve"
    key Escape
    scene asha
    sleep 0.5
    [[ ! -e $face/camera ]] || fail "the camera stayed on after Cancel"
    [[ $(md5sum <"$face/state/4242") == "$before" ]] || fail "a cancelled set-up changed the data"
    at face-admin
    value "allowed with the password" on face-admin
    sleep 0.4
    shot "$look-f-admin-on"
    # "Remove" is the right of the two, and asks nothing.
    at face
    expect "removed at once" "Set up" st "r['face']['value']"
    [[ ! -e $face/state/4242 ]] || fail "the face data is still there"
    is "no administrator switch without a face" false '"face-admin" in r'
    sleep 0.4
    shot "$look-g-removed"
    scene asha webcam
    click 225 423
    expect "Accounts" accounts st 'a["page"]'
    at page:signin
    expect "one sentence for an ordinary camera" "Not available" st "r['face']['value']"
    sleep 0.4
    shot "$look-8-ordinary"
    scene asha
    kill "$app" 2>/dev/null || true
    pkill -f "$theirs/nexus-settings" || true
    wait "$app" 2>/dev/null || true
    stop_comp
    pass "$look: from Accounts by mouse: set up, tried, improve cancelled, administrator switch, removed, ordinary camera"
done

# Nothing to show without any camera.
scene asha no-camera
start_comp kind-no-camera
chmod o+rx "$XDG_RUNTIME_DIR" "$XDG_RUNTIME_DIR/$sock"
chmod o+w "$XDG_RUNTIME_DIR/$sock"
rm -f "$theirs/debug.sock"
setpriv --reuid=4242 --regid=4242 --clear-groups env HOME="$theirs" XDG_CONFIG_HOME="$theirs/config" \
    XDG_DATA_HOME="$theirs/data" XDG_STATE_HOME="$theirs/state" \
    WAYLAND_DISPLAY="$XDG_RUNTIME_DIR/$sock" XDG_RUNTIME_DIR="$theirs" "$theirs/nexus-settings" --page signin \
    >>"$out/settings-kinds.log" 2>&1 &
app=$!
expect "the page" true st '"pin" in r'
is "nothing without a camera" false '"face" in r'
pkill -f "$theirs/nexus-settings" || true
wait "$app" 2>/dev/null || true
stop_comp
! grep -q panicked "$out"/settings*.log "$out/faced.log" || fail "a panic was logged"
pass "nothing is shown without a camera"
