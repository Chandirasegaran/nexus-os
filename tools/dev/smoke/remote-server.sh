# nexus-remoted against FreeRDP: right and wrong password, lock-out, nothing but
# TLS with Network Level Authentication, one connection at a time. The picture
# is the test picture.
# shellcheck shell=bash
command -v xfreerdp3 >/dev/null || { echo "SKIP [remote-server]: no xfreerdp3 in this image"; exit 0; }
. "$(dirname "${BASH_SOURCE[0]}")/lib.sh"
folder=$XDG_RUNTIME_DIR/identity port=33900
password=$(head -c 12 /dev/urandom | od -An -tx1 | tr -d ' \n')

printf 'tester\n%s\n' "$password" |
    "$bin/nexus-remoted" --test-picture 127.0.0.1:$port "$folder" >"$out/server.log" 2>&1 &
server=$!
wait_for "$out/server.log" 'listening'
rdp() { # password, more arguments...
    local word=$1
    shift
    timeout 20 xfreerdp3 /v:127.0.0.1:$port /u:tester "/p:$word" /cert:ignore "$@" >"$out/client.log" 2>&1
}

[[ $(stat -c %a "$folder/key.der") == 600 ]] || fail "the private key is readable by others"
rdp "$password" /auth-only || { tail -5 "$out/client.log"; fail "the right password is refused"; }
pass "right password"
rdp "$password" /auth-only /sec:tls && fail "TLS without Network Level Authentication was let in"
rdp "$password" /auth-only /sec:rdp && fail "old RDP security was let in"
pass "nothing but Network Level Authentication"

rdp "$password" /size:1024x768 /decorations &
client=$!
colour_at() { shot see; colour see "$1" "$2"; }
# The fourth and first bars of the test picture, red and blue.
expect "red bar" E61414 colour_at 448 300
expect "blue bar" 1414E6 colour_at 64 300
shot picture
rdp "$password" /auth-only && fail "a second connection was let in"
kill -0 "$client" || fail "the first connection was ended"
pass "one at a time"
kill "$client"
wait "$client" 2>/dev/null || true
wait_for "$out/server.log" 'disconnected'

n=1
for pause in 1.2 2.2 4.2 8.2; do
    rdp "not the password" /auth-only && fail "a wrong password was let in"
    wait_for "$out/server.log" 'wrong name or password' $n
    n=$((n + 1))
    sleep "$pause"
done
rdp "not the password" /auth-only && fail "a wrong password was let in"
wait_for "$out/server.log" 'shut out'
sleep 17
rdp "$password" /auth-only && fail "locked out, and let in all the same"
pass "five wrong passwords lock out"
grep -qE "$password|not the password" "$out/server.log" && fail "a password is in the log"
kill "$server"
pass "done"
