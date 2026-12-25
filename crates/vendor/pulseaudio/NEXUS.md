pulseaudio 0.3.2 (MIT) as published, without its examples, with one fix:
a value that this version does not know no longer makes the whole reply
unreadable. A television that decodes Dolby TrueHD or DTS-HD took the sound list
of the desktop away, again after every restart.

- `src/protocol/serde/format_info.rs`: the two formats; any other is `Any`.
- `src/protocol/serde.rs`: `read_known`, used for the state of a sink, source or
  port and for the type of a port.
- `src/protocol/command/card_info.rs`: a negative latency offset of a port is
  read as 0.
