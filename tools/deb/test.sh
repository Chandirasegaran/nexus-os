#!/usr/bin/env bash
# Taking over an installed 0.1.0, cut short at every step, then finished: no
# setting the person changed is lost. And what installs by itself after a new
# install and after an upgrade. Runs the real preinst, postinst and postrm under
# the real dpkg, each case in its own container.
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
updates||fresh
updates||upgrade
updates||chose
updates||off-by-hand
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

# Nothing here may act on a real system.
for c in systemctl pam-auth-update udevadm update-initramfs update-grub update-alternatives \
  fc-cache glib-compile-schemas usermod systemd-sysusers; do
  printf '#!/bin/sh\necho %s "$@" >>/tmp/calls\n' "$c" >/tmp/stubs/$c
  chmod 755 /tmp/stubs/$c
done
export PATH=/tmp/stubs:$PATH
: >/tmp/calls

# What installs by itself: off on a new computer; one that had it keeps it,
# once. dpkg gets no terminal here, so a question about a setting would fail.
if [[ $script == updates ]]; then
  choices=/var/lib/nexus/apps/choices.json
  old=/etc/apt/apt.conf.d/20auto-upgrades
  one=/etc/apt/apt.conf.d/61nexus-updates
  new() {
    bash "$src/tools/deb/make.sh" "$src" /tmp/bins "$1" /tmp/out >/dev/null
    dpkg --force-depends -i "/tmp/out/nexusos-$1.deb" </dev/null >/tmp/dpkg.log 2>&1 || die "installing $1 failed"
  }
  chosen() { cat "$choices" 2>/dev/null || echo none; }
  if [[ $finish != fresh ]]; then
    # The package before this one: the old setting, and nothing that looks.
    mkdir -p /tmp/before/DEBIAN /tmp/before/etc/apt/apt.conf.d /tmp/out
    cp "$src/distro/overlay$old" "/tmp/before$old"
    echo "$old" >/tmp/before/DEBIAN/conffiles
    printf 'Package: nexusos\nVersion: 0.1.2\nArchitecture: amd64\nMaintainer: t <t@invalid>\nDescription: before\n' >/tmp/before/DEBIAN/control
    dpkg-deb --root-owner-group -b /tmp/before /tmp/out/before.deb >/dev/null
    dpkg -i /tmp/out/before.deb </dev/null >/tmp/dpkg.log 2>&1 || die "the version before"
    mkdir -p /var/lib/nexusos && touch /var/lib/nexusos/settled
  fi
  case $finish in
    chose)
      mkdir -p "$(dirname "$choices")"
      echo '{"auto_fixes":false,"ask_new_version":false}' >"$choices"
      printf 'APT::Periodic::Unattended-Upgrade "0";\n' >/etc/apt/apt.conf.d/60nexus-update-choices
      want='{"auto_fixes":false,"ask_new_version":false}' ;;
    off-by-hand)
      sed -i 's/Unattended-Upgrade "1"/Unattended-Upgrade "0"/' "$old"
      echo '// mine' >>"$old"
      want='{"auto_fixes":false}' ;;
    upgrade) want='{"auto_fixes":true}' ;;
    fresh) want=none ;;
  esac
  new 0.1.3
  [[ $(chosen) == "$want" ]] || die "choices after the first: $(chosen), not $want"
  grep -qx 'APT::Periodic::Unattended-Upgrade "0";' "$one" || die "unattended-upgrades is not switched off"
  [[ ! -e /etc/apt/apt.conf.d/60nexus-update-choices ]] || die "the old file of Settings stayed"
  [[ $finish != off-by-hand ]] || grep -qx '// mine' "$old" || die "lost the change in $old"
  # A second upgrade looks no more, and keeps what was changed since.
  echo '// mine' >>"$one"
  [[ $finish != upgrade ]] || echo '{"auto_fixes":false}' >"$choices"
  [[ $finish != upgrade ]] || want='{"auto_fixes":false}'
  new 0.1.4
  [[ $(chosen) == "$want" ]] || die "choices after the second: $(chosen), not $want"
  grep -qx '// mine' "$one" || die "lost the change in $one"
  exit 0
fi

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
