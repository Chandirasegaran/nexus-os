#!/usr/bin/env bash
# Taking over an installed 0.1.0, cut short at every step, then finished: no
# setting the person changed is lost. Runs the real preinst, postinst and postrm
# under the real dpkg, each case in its own container.
#   tools/deb/test.sh            all cases
#
# A case kills dpkg and the script at one line, which leaves what a power cut
# leaves, apart from writes not yet on the disk: those are what the `sync` lines
# are for, and only a virtual machine can show them.
set -euo pipefail
root="$(cd "$(dirname "$0")/../.." && pwd)"
image=nexusos-iso-builder
if [[ ${1:-} != --inside ]]; then
  docker build -q -t "$image" "$root/tools/iso" >/dev/null
  failed=0
  # <script>|<line the cut comes after>|<how it is finished>
  while IFS='|' read -r script line finish; do
    if docker run --rm --init -i --memory 1g -v "$root:/src:ro" "$image" \
      bash /src/tools/deb/test.sh --inside "$script" "$line" "$finish" </dev/null; then
      echo "PASS  $script: ${line:-no cut} -> $finish"
    else
      echo "FAIL  $script: ${line:-no cut} -> $finish"; failed=1
    fi
  done <<'CASES'
none||install
preinst|: >"$lib/takeover"|install
preinst|mv -T "$kept$file.nx-tmp" "$kept$file"|install
preinst|cp -a --remove-destination "$file" "$kept$file.nx-tmp"|install
preinst|sync|install
preinst|rm -f "$file"|install
preinst|END|install
postinst|cp -a --remove-destination "$lib/kept$file" "$file"|configure
postinst|cp -a --remove-destination "$lib/kept$file" "$file"|install
postinst|rm -rf "$lib/kept"|configure
postinst|rm -rf "$lib/kept"|install
postinst|mv "$had.nx-tmp" "$had"|configure
postinst|echo "$unit" >>"$had"|configure
postinst|echo "$unit" >>"$had"|install
postinst|touch "$lib/settled"|configure
postinst|rm -f "$lib/takeover"|configure
postinst|rm -f "$lib/takeover"|install
postinst|' "$1" >"$1.nx-tmp" |configure
postinst|mv -T "$1.nx-tmp" "$1"|configure
postinst|mv -T "$1.nx-tmp" "$1"|install
CASES
  exit $failed
fi

# Inside the container from here.
script=$2 line=$3 finish=$4
die() { echo "  $*" >&2; [ ! -f /tmp/dpkg.log ] || tail -15 /tmp/dpkg.log >&2; exit 1; }

src=/tmp/src
mkdir -p "$src" /tmp/bins /tmp/stubs
cp -r /src/tools /src/distro /src/assets /src/config /src/apps /src/crates /src/docs "$src/"
for p in nexus-comp nexus-shell nexus-system-helper libpam_nexus_pin.so libpam_nexus_face.so; do echo "$p" >/tmp/bins/$p; done

# A pretend 0.1.0: every setting as shipped, unowned, with its sums.
bash "$src/tools/deb/stage.sh" "$src" /tmp/bins /tmp/new
mapfile -t settings < <(cd /tmp/new && find etc -type f | sed 's|^|/|' | sort)
changed=/etc/xdg/foot/foot.ini linked=/etc/xdg/mimeapps.list same=${settings[0]}
: >"$src/tools/deb/md5-0.1.0"
for f in "${settings[@]}"; do
  mkdir -p "$(dirname "$f")"
  echo "0.1.0 $f" >"$f"
  md5sum "$f" >>"$src/tools/deb/md5-0.1.0"
done
echo '# mine' >>"$changed"
echo '# mine, behind a link' >/root/my-apps && ln -sfn /root/my-apps "$linked"
cp "/tmp/new$same" "$same"
echo nexus-comp >/usr/bin/nexus-comp
# The login screen's PAM file as 0.1.2 left it.
mkdir -p /etc/pam.d
printf '%s\n' 'auth    requisite    pam_nologin.so' \
  'auth    [success=done default=ignore]    pam_nexus_face.so mark' \
  'auth    [success=done default=ignore]    pam_nexus_pin.so' \
  '@include login' 'auth    optional    pam_nexus_pin.so reset' '# mine' >/etc/pam.d/greetd

if [[ $script != none ]]; then
  [[ $line == END ]] && echo 'kill -9 $PPID $$' >>"$src/tools/deb/$script"
  if [[ $line != END ]]; then
    awk -v at="$line" '{ print }
      !done { t = $0; sub(/^ +/, "", t); if (index(t, at) == 1) { print "kill -9 $PPID $$"; done = 1 } }
      END { exit !done }' "$src/tools/deb/$script" >/tmp/cut || die "no such line in $script: $line"
    cp /tmp/cut "$src/tools/deb/$script"
  fi
fi
bash "$src/tools/deb/make.sh" "$src" /tmp/bins 0.1.1 /tmp/out >/dev/null

# Nothing here may act on a real system.
for c in systemctl pam-auth-update udevadm update-initramfs update-grub update-alternatives \
  fc-cache glib-compile-schemas usermod systemd-sysusers; do
  printf '#!/bin/sh\necho %s "$@" >>/tmp/calls\n' "$c" >/tmp/stubs/$c
  chmod 755 /tmp/stubs/$c
done
export PATH=/tmp/stubs:$PATH
: >/tmp/calls
install() { dpkg --force-depends -i /tmp/out/nexusos-0.1.1.deb </dev/null >/tmp/dpkg.log 2>&1; }

if [[ $script == none ]]; then
  install || die "the installation failed"
else
  install && die "the cut did not happen"
  # The same package without the cut would be other bytes; only the script
  # that runs again matters, and the line that cut it is taken out of it.
  sed -i '/^kill -9 \$PPID \$\$$/d' /var/lib/dpkg/info/nexusos.postinst 2>/dev/null || true
  sed -i '/^kill -9 \$PPID \$\$$/d' "$src/tools/deb/$script"
  if [[ $finish == configure ]]; then
    dpkg --force-depends --configure -a </dev/null >/tmp/dpkg.log 2>&1 || die "dpkg --configure -a failed"
  else
    bash "$src/tools/deb/make.sh" "$src" /tmp/bins 0.1.1 /tmp/out >/dev/null
    install || die "installing again failed"
  fi
fi

[[ $(dpkg-query -W -f='${Status}' nexusos) == "install ok installed" ]] || die "not installed"
grep -qx '# mine' "$changed" || die "lost the change in $changed"
[[ -L $linked && $(readlink "$linked") == /root/my-apps ]] || die "lost the link $linked"
grep -q 'behind a link' "$linked" || die "lost what the link points at"
for f in "${settings[@]}"; do
  [[ -e $f ]] || die "missing: $f"
  [[ $f == "$changed" || $f == "$linked" ]] || cmp -s "$f" "/tmp/new$f" || die "still the old one: $f"
done
left="$(find /var/lib/nexusos /etc -name kept -o -name takeover -o -name '*.nx-*' -o -name '*.nexusos-old' -o -name '*.dpkg-*')"
# dpkg itself leaves this beside a linked setting; nothing reads it.
left="$(grep -vx "$linked.dpkg-new" <<<"$left" || true)"
[[ -z $left ]] || die "left behind: $left"
[[ -e /var/lib/nexusos/settled ]] || die "no settled mark"
want='auth    requisite    pam_nologin.so
auth    [success=1 default=ignore]    pam_nexus_face.so mark
auth    [success=ignore default=3]    pam_nexus_pin.so
auth    [success=ignore default=1]    pam_nexus_keyring.so keyring
auth    optional    pam_gnome_keyring.so
auth    sufficient    pam_permit.so
@include login
auth    optional    pam_nexus_pin.so reset
# mine'
[[ $(cat /etc/pam.d/greetd) == "$want" ]] || die "the login screen's PAM file: $(cat /etc/pam.d/greetd)"
for u in nexus-charge.service $(cat "$src/tools/deb/units-0.1.0"); do
  grep -qx "$u" /var/lib/nexusos/enabled-units || die "not recorded: $u"
done
! grep -q '^pam-auth-update\|^usermod\|set-default' /tmp/calls || die "treated as a new computer"
