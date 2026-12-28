#!/usr/bin/env bash
# The login screen's PAM file as postinst writes it: who gets in, and what the
# keyring module is given, in every state of the modules, with real libpam.
# Also that postinst writes the same text on a new and on an older system.
# accounts
source "$(dirname "$0")/lib.sh"
[[ -f /.dockerenv && $(id -u) == 0 ]] || { echo "SKIP [$name]: needs root in a container"; exit 0; }
source "$(dirname "$0")/keyring.bash"

# postinst's part for greetd, on copies of the file.
work=/tmp/keyring-walk
rm -rf "$work" && mkdir -m 755 "$work"
greetd_file "$work/greetd"
load_postinst
write() { nexus_greetd_pam "$1"; }
cp "$work/greetd" "$work/new"
write "$work/new" || fail "a new system is refused"
cp "$work/new" "$work/again"
write "$work/again" && cmp -s "$work/new" "$work/again" || fail "a second run changes it"
old_pin='auth    [success=done default=ignore]    pam_nexus_pin.so'
old_face='auth    [success=done default=ignore]    pam_nexus_face.so mark'
older() { # lines before the include
    awk -v before="$1" '/^@include login$/ { print before; print; print "auth    optional    pam_nexus_pin.so reset"; next } { print }' "$work/greetd" >"$work/old"
    chmod 640 "$work/old"
}
nologin='auth    requisite    pam_nologin.so'
for before in "$nologin"$'\n'"$old_pin" "$nologin"$'\n'"$old_face"$'\n'"$old_pin"; do
    older "$before"
    write "$work/old" || fail "an older system is refused"
    cmp -s "$work/old" "$work/new" || fail "an older system ends elsewhere: $(diff "$work/old" "$work/new")"
    [[ $(stat -c %a "$work/old") == 640 ]] || fail "the file's permissions changed"
done
for before in "$old_pin" "$nologin"$'\n'"$old_pin"$'\n''auth    required    pam_time.so' \
    "$nologin"$'\n''auth    sufficient    pam_nexus_pin.so' "$nologin"$'\n'"$old_pin"$'\n'"$old_face"; do
    older "$before"
    cp "$work/old" "$work/owner"
    ! write "$work/old" || fail "an owner's file was rewritten: $before"
    cmp -s "$work/old" "$work/owner" || fail "an owner's file changed"
done
[[ ! -e $work/old.nx-tmp ]] || fail "a part file is left"
pass "postinst: new and older systems end the same; an owner's own text stays"

build_spy "$work/pam_spy.so"
install_modules
account kiran 4244
python3 -I "$root/tools/dev/smoke/keyring_mocks.py" "$work" < <(printf %s "$pw") >"$out/mocks.log" 2>&1 &
wait_for "$out/mocks.log" ready
printf %s "$pw" | python3 -I "$root/tools/dev/smoke/pam_walk.py" "$work/new" kiran "$work" "$work/pam_spy.so" >"$out/walk.log" 2>&1 || {
    cat "$out/walk.log"
    fail "the PAM file lets the wrong one in, or gives the keyring the wrong token"
}
cat "$out/walk.log"
pass "who gets in and what the keyring gets, with every module present and missing"
