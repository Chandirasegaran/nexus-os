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
