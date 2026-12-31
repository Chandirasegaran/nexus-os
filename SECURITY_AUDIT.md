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

## Second part (31 December 2026): the parts that guard the computer

The code was read and the changes tested with unit tests. Nothing here was
tried on a running NexusOS, in a virtual machine or with a fingerprint reader.

### Found and fixed

| Area | Fault | Fix | Test |
|---|---|---|---|
| Repair of a half-unpacked NexusOS (`nexus-appd`) | The newest `nexusos` package was used, also one that had only been opened to look at it, which needs no password. Its scripts would run as root | Only apt's cache and the file of an allowed install | `a_file_that_was_only_opened_never_mends_an_install` |
| Undo (`nexus-appd`) | The packages kept for undo, with the computer's settings files in them, could be read by every account | The folder is root's alone, also on older installs | `kept_packages_are_for_root_alone` |
| Password window (`nexus-ask`) | Adding a fingerprint could be allowed with the PIN or a finger, although the document says it takes the password | The window offers neither for it | `adding_a_way_to_sign_in_takes_the_password` |
| Password window (`nexus-ask`) | Text from the asking program could turn the writing direction, so a command under Details could read as another | Such signs are taken out | `text_from_a_program_cannot_reorder_or_break_the_line` |

### Checked, nothing changed

- Lock screen in `nexus-comp`: locking and unlocking, input, screen capture and
  clipboard while locked, a crashed lock program, sleep, a screen plugged in.
- Remote desktop: the limit on wrong tries, who may connect, the certificate and
  key files, the firewall rules, clipboard and capture while locked.
- Root services: the arguments of firewall and `ip` commands, the choices for the
  boot menu, the polkit subject (the caller's bus name, not a process number).
- Which updates install by themselves.

### Ideas, not done

- Automatic updates trust a source by the names in its `Release` file, and all
  of `packages.mozilla.org` by its host. Tie each to its signing key, and
  Mozilla's to Firefox's packages.
- While the password window is open a touch on the fingerprint reader approves
  the request. Ask for a button first.
- Ending a hotspot or lifting a blocked device does not check that the caller is
  the one who started it.

### Not checked

- The libraries under remote desktop (IronRDP), including the size limits before
  sign-in, and the other vendored crates. Firefox.
- The lock and login programs themselves, beyond what the window manager lets
  them do.
- Casting, the file chooser portal, the installer.
