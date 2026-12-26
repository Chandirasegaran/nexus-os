#!/bin/bash
# In a container with xrdp: a server with a user made here, whose session is one
# terminal that writes down what is typed and clicked in it.
#   rdp-xrdp.sh TEST-BINARY    runs the client's live test against it
#   . rdp-xrdp.sh              only the functions, for the smoke scenario
[[ -f /.dockerenv ]] || exit 2

rdp_user=rdptest
rdp_typed=/tmp/rdp-typed
rdp_pids=()

start_xrdp() {
  rdp_password=$(head -c 12 /dev/urandom | od -An -tx1 | tr -d ' \n')
  id "$rdp_user" >/dev/null 2>&1 || useradd -m -s /bin/bash "$rdp_user"
  echo "$rdp_user:$rdp_password" | chpasswd
  cat >"/home/$rdp_user/.xsession" <<'NX_SESSION'
exec xterm -geometry 80x24+0+0 -e sh -c 'stty -icanon min 1; echo ready >/tmp/rdp-typed; printf "\033[?1000h"; cat -v >>/tmp/rdp-typed'
NX_SESSION
  chown "$rdp_user:$rdp_user" "/home/$rdp_user/.xsession"
  rm -f "$rdp_typed"
  mkdir -p /run/xrdp
  xrdp-sesman --nodaemon >/tmp/sesman.log 2>&1 &
  rdp_pids+=($!)
  start_xrdp_listener
}

start_xrdp_listener() {
  xrdp --nodaemon >/tmp/xrdp.log 2>&1 &
  xrdp_pid=$!
  rdp_pids+=("$xrdp_pid")
  local _
  for _ in $(seq 100); do
    (exec 3<>/dev/tcp/127.0.0.1/3389) 2>/dev/null && return 0
    sleep 0.1
  done
  echo "xrdp did not start"
  return 1
}

# Another certificate, as a computer set up again (or a false one) would show.
new_xrdp_certificate() {
  kill "$xrdp_pid"
  wait "$xrdp_pid" 2>/dev/null || true
  rm -f /etc/xrdp/cert.pem /etc/xrdp/key.pem
  openssl req -x509 -newkey rsa:2048 -nodes -days 2 -subj /CN=other \
    -keyout /etc/xrdp/key.pem -out /etc/xrdp/cert.pem 2>/dev/null
  start_xrdp_listener
}

if [[ ${BASH_SOURCE[0]} == "$0" ]]; then
  set -eu
  start_xrdp
  trap 'kill "${rdp_pids[@]}" 2>/dev/null || true' EXIT
  r=0
  NX_RDP_HOST=127.0.0.1 NX_RDP_USER=$rdp_user NX_RDP_PASSWORD=$rdp_password NX_RDP_TYPED=$rdp_typed \
    timeout 120 "$1" --ignored --nocapture live_test::certificate || r=$?
  if [ "$r" != 0 ]; then
    echo "--- xrdp"; tail -15 /tmp/xrdp.log; echo "--- sesman"; tail -15 /tmp/sesman.log
    echo "--- typed"; head -20 "$rdp_typed" 2>/dev/null || true
  fi
  exit "$r"
fi
