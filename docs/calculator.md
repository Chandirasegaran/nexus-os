# Calculator

Plan of 23 December 2026. Native Rust (`apps/nexus-calc`, `nexus-ui`). The look
is `prototypes/desktop/project/Calculator.dc.html`. The old `nexus-calc` library
works with `f64` only and is replaced; its tests are kept as cases.

## Modes (tabs on the title line)

| Mode | What it does |
|---|---|
| **Standard** | digits, + − × ÷, %, ±, backspace, C and CE, memory (MC MR M+ M−) |
| **Scientific** | powers, roots, sin cos tan and inverse, degrees or radians, ln log, n!, π, e, brackets, mod, 1/x |
| **Programmer** | hex, decimal, octal, binary side by side; 8 to 64 bits; and or xor not, shifts; click a bit to flip it |
| **Convert** | length, weight, temperature, area, volume, speed, time, data, energy, pressure, angle; currency |
| **Date** | days between two dates, add or take away days, age |
| **Money** | GST added or taken out (5, 12, 18, 28 % or own), discount, loan instalment (EMI) with a table, split a bill |

First version: Standard, Scientific, Programmer, Convert without currency, Date.
Second: Money, currency, graphs.

## Right answers

- One engine in `shell-core`, shared with the search bar, so both always agree.
- Exact decimals and fractions for + − × ÷ and whole powers: `0.1 + 0.2` is
  `0.3`, `1 ÷ 3 × 3` is `1`. Functions such as sin use at least 30 digits and
  show 12 to 16.
- Normal order of operations: `2 + 3 × 4` is `14`. The whole sum stays visible
  and can be edited in the middle.
- `100 + 10 %` is `110`, like Windows and phones; `10 %` alone is `0.1`.
- Clear words for errors: "Can't divide by zero", "Something is missing after ×".
  Never NaN, never a frozen window: size and time of a sum are limited
  (`9^9^9^9` ends with "Too large").
- Numbers follow the region: Indian grouping `12,34,567` or `1,234,567`, comma or
  point for decimals. Pasted numbers in either form are understood.

## Use

- The answer shows in grey while typing; Enter makes it final.
- **History** beside the keys when the window is wide, else behind a button:
  click to use an answer again, pin, copy, delete one or all. Kept on this
  computer; can be switched off.
- Copy takes the full answer; right click also offers it with grouping.
- Everything works by keyboard; the Calculator key on keyboards opens it.
- "Keep on top" and a small size for use beside another app.
- The window grows from a phone-like shape to keys and history side by side.
- Keys press in with a short spring; the answer slides up. Reduced motion fades.
- Screen readers hear key names and the answer.
- Search bar: `45*12`, `18% of 2500`, `5 km in miles`, `0xff in decimal` answer at
  once, with Enter to copy.

## Currency

Rates need the internet, so it asks once. One small daily download from the
European Central Bank's public list, with the date shown; works on with the last
rates when offline. Check the terms of use before the release.

## Limits and tests

- Opens within 200 ms, under 40 MB, 0 frames when idle.
- About 300 engine cases, checked against `bc`, and random sums compared with it;
  random text must never crash it.
- Screen tests: every key by mouse and keyboard, each mode, paste, history,
  light and dark, 100 to 200 % scale.
