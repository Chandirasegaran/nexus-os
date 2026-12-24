# Printing

- `crates/nexus-print`: our IPP client for CUPS. Every answer is treated as
  hostile: at most 4 MiB, limited counts and depth, cleaned text, a time limit
  on each call. Documents up to 256 MiB.
- Settings, "Printers and scanners": find or give an address, add, default,
  pause, test page, waiting jobs with Cancel, ink, paper and two-sided
  defaults. Rights: CUPS's `lpadmin` group (our users are in it); there is no
  password question.
- Print portal (`crates/nexus-portal`, `print.rs` and `nexus-portal-print`):
  Firefox, GTK programs, our text editor and Photos. Nothing is printed or
  saved without the window; a token from PreparePrint is good once.
- CUPS listens on its socket only, shares nothing, starts when asked.
  `cups-browsed` is not in the image (the hook refuses it).
- Firewall: only mDNS answers come in.
- Test: `tools/dev/smoke/printers.sh` with cupsd and `ippeveprinter`.

Not done: scanning itself (scanners are only listed), USB printers without IPP
have had no test with a device.
