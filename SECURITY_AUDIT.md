# NexusOS Security Audit & Vulnerability Fixes

Performed autonomous static & attack-surface audit across all NexusOS crates and configs.

## Vulnerabilities Found & Fixed
| ID | Component | Issue | Fix | Regression Test |
| :--- | :--- | :--- | :--- | :--- |
| SEC-01 | `nexus-files` | `unique_path` allowed `../`, `/`, `\`, `\0` in filenames (path traversal) | Added `is_safe_filename()` validation and safe fallback | `security_rejects_traversal_and_null_bytes` |
| SEC-02 | `nexus-files` | `dir_size` followed symlinks (cycle DoS / outside-root read) | Switched to `fs::symlink_metadata` and skipped symlinks | Verified in `nexus-files` |
| SEC-03 | `nexus-calc` | Unbounded recursion on nested parentheses (stack-overflow DoS) | Added `MAX_DEPTH = 64` and `MAX_INPUT_LEN = 4096` guards | `edge_cases_and_errors` |
| SEC-04 | `nexus-greeter` | Control characters `< 0x20` not escaped in `greetd` JSON encoder | Escaped all control bytes as `\u00XX` | `greetd_frame_roundtrip_and_escaping` |
| SEC-05 | `nexus-installer` | Device IDs not validated before planning disk operations | Added strict `is_safe_dev_path()` (`/dev/[a-zA-Z0-9/_-]+`) | `security_rejects_injected_device_paths` |
| SEC-06 | `nexus-settings` | Control chars in `wallpaper`/`default_shell` INI values | Reject control characters during `from_ini()` parsing | `settings_ini_roundtrip_and_invalid_values` |

## Baseline Hardening Verified
- `nftables.conf`: Default-deny incoming (`policy drop`), established/related allowed, loopback allowed.
- Debian security updates install by themselves only when "Install updates by themselves" is on; it is off on a new installation (kept on for systems that had it). Waiting fixes are told daily. `unattended-upgrades` is switched off in favour of `nexus-appd`, which keeps an undo ([docs/upgrades.md](docs/upgrades.md#what-installs-by-itself)).
- `nexus-installer`: Refuses to wipe existing EFI System Partition during dual boot.

## Corrections since

This first audit is from the time before the first release. Two of its lines were wrong later and are gone:

- **Encrypted DNS is not switched on.** `config/security/resolved-dot.conf` exists, but nothing installs it.
- Howdy and `pam-nexus-biometric` are not used. Sign-in with PIN, fingerprint and face is in [docs/login-lock.md](docs/login-lock.md) and [docs/face-unlock.md](docs/face-unlock.md).

What is still to be reviewed is in issue #5: every Debian package on the image, and the rules for sign-in and updates.

## Review of 31 December 2026: the image's packages, sign-in and updates

For issue #5. A review by reading the code and the files of the released
0.1.2.1 image, with unit tests for what was changed. Not a penetration test.

### Debian packages

`tools/ci/packages-check.py` now compares every package of an ISO with Debian's
security tracker, and `release.sh` runs it ([docs/upgrades.md](docs/upgrades.md#debians-packages-before-a-release)).
It ran on GitHub on 31 December 2026 with Debian's real data (workflow
"Packages"), over the 1170 packages of the 0.1.2.1 image:

- **No package lacks a fix that Debian offers for trixie.**
- 1171 known problems have no fix from Debian yet, 877 of them in the kernel.
  The tool lists them; none is rated "high" by Debian, so none stops a release.
  Most are new and not rated yet. Nobody went through them one by one.
- 1189 more are called unimportant, or are left open, by Debian itself.
- Firefox comes from Mozilla and is not in Debian's list.

`tools/ci/packages-accepted.txt` is empty. The list changes every day: the
check runs again for each release.

### Found and fixed

| ID | Where | What was wrong | Test |
| :--- | :--- | :--- | :--- |
| SEC-07 | `nexus-authd` | A program could keep every place of the PIN service, by sending slowly or many at once, so that PIN sign-in stopped for everybody (the password still worked) | `a_request_sent_slowly_does_not_keep_its_place`, `one_account_cannot_take_every_place`, `root_always_finds_a_place` |
| SEC-11 | `nexus-authd` | Password tries sent side by side were all checked before the first wrong one set a wait, so the growing wait could be skipped | `two_tries_at_once_ask_pam_only_once` |
| SEC-08 | `nexus-greeter` | The note of who signed in last lies in a folder anybody may write to; a pipe planted there before the login screen wrote its own would have stopped it | `a_planted_last_user_is_neither_read_nor_waited_for` |
| SEC-09 | `nexus-installer` | Every installation kept the TLS key `ssl-cert-snakeoil.key` of the image, which anybody can read out of the ISO. Nothing of NexusOS serves with it; a server installed later might | The command was run inside the files of the 0.1.2.1 image and made a new key; **no installation was tried** |
| SEC-10 | `nexus-installer` | A huge size in a plan by hand overflowed before it was compared | `refuses_hostile_wishes`, which failed in a debug build |

Computers installed up to 0.1.2.1 keep the shared key of SEC-09. Where a server
uses it: `sudo make-ssl-cert generate-default-snakeoil --force-overwrite`.

### Looked at, and stays

- **Live system rules** (password-free `sudo` and polkit for `live`): written at
  start into memory only; the installer copies the untouched image and removes
  the listed live files. The build refuses an image with `NOPASSWD` or a password.
- **apt:** Debian's, Mozilla's and our sources are signed; our source and
  Mozilla's have their own key and are pinned to their own packages. No source
  is trusted without a signature outside the tests.
- **Firewall:** incoming is dropped, but for answers, ping and printer discovery.
- **polkit:** what is allowed without a password is for the person at the screen
  only. It includes looking for updates, downloading them and opening a `.deb`,
  which root then reads with `dpkg-deb`; installing asks for the password.
- **Undo the last update** in the boot menu asks no password. Whoever is at the
  keyboard can already change how the computer starts.
- **Face service:** one account can hold all its 8 places while it sets up, so
  that others' face unlock waits. The password and PIN are not affected.

### Ideas not tried on a running system, so not done

- `nexus-authd.service`: add `SystemCallFilter=@system-service`,
  `ProtectKernelLogs`, `ProtectClock`, `ProtectHostname`, `RestrictRealtime`.
- `nexus-boot.service`: add `CapabilityBoundingSet` and `RestrictAddressFamilies`.

### Not checked

The remote desktop, the window manager's handling of the lock screen, the
password window, the code of the system helper and the boot menu service
(their policies, units and document were read), the undo and repair code of
`nexus-appd`, vendored crates, and Firefox, which is Mozilla's. Nothing was
tried on a running NexusOS: no virtual machine, and no desktop test.
