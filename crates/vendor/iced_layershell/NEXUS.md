iced_layershell 0.19.1 (MIT) as published, with one fix in `src/conversion.rs`:
`Interaction::Idle`, "nothing special here", was sent as the waiting pointer. The
busy circle showed over empty places of our panels, and as it turns, the screen
was drawn all the time. It is the arrow now. `ResizingDiagonallyUp` was the other
diagonal. `tools/dev/smoke/shell-quick.sh` fails without this.
