# Shared by keyring.sh and keyring-pam.sh.
# shellcheck shell=bash
# Test values for this container's own throw-away accounts.
pw=nx-Quartz-7731-lamp

# greetd's PAM file as Debian ships it.
greetd_file() {
    printf '%s\n' '#%PAM-1.0' '@include login' '' \
        '-auth        optional        pam_gnome_keyring.so' \
        '-auth        optional        pam_kwallet5.so' '' \
        '-session     optional        pam_gnome_keyring.so auto_start' \
        '-session     optional        pam_kwallet5.so auto_start' >"$1"
}
load_postinst() {
    eval "$(sed -n '/^# >>> greetd pam$/,/^# <<< greetd pam$/p' "$root/tools/deb/postinst")"
    declare -F nexus_greetd_pam >/dev/null || fail "no greetd part in postinst"
}
build_spy() { cc -shared -fPIC -o "$1" "$root/tools/dev/smoke/pam_spy.c" -lpam && chmod 755 "$1"; }
install_modules() {
    local built="${CARGO_TARGET_DIR:-$root/target}/release" to=/usr/lib/x86_64-linux-gnu/security
    install -m 644 "$built/libpam_nexus_pin.so" $to/pam_nexus_pin.so
    install -m 644 "$built/libpam_nexus_pin.so" $to/pam_nexus_keyring.so
    install -m 644 "$built/libpam_nexus_face.so" $to/pam_nexus_face.so
}
# The login screen of a later scenario shows every account there is, so those
# made here go again.
made=()
remove_accounts() { local u; for u in "${made[@]}"; do userdel -rf "$u" 2>/dev/null || true; done; }
trap 'kill $(jobs -p) 2>/dev/null || true; remove_accounts' EXIT
account() { # name uid
    id "$1" >/dev/null 2>&1 || { useradd -u "$2" -m "$1"; made+=("$1"); }
    printf '%s:%s\n' "$1" "$pw" | chpasswd
}
