# Progress

A phase is ticked only after its check in [docs/PLAN.md](docs/PLAN.md) passes on a running system.

- [x] Phase 0: prove the risky parts. iced stays: the task bar uses 8 MB with software drawing. The compositor uses 94 MB with software OpenGL; real graphics chips are not measured yet
- [ ] Phase 1: a real window manager. The live ISO boots into our desktop in QEMU: windows, snap, workspaces, second monitor, Firefox and crash recovery pass `tools/iso/test-desktop.sh`. Open: a black flash of about one frame at boot in some runs, and a day of real use on real hardware
- [ ] Phase 2: the shell
- [ ] Phase 3: boot, login and lock
- [ ] Phase 4: apps
- [ ] Phase 5: install and update
- [ ] Phase 6: ready for others

## Logic that exists but is not connected to anything yet

These have unit tests. Their programs only print a line and exit.

- `nexus-files`, `nexus-calc`, `nexus-taskman`, `nexus-settings`, `nexus-apps`, `nexus-accessories`, `nexus-terminal`
- `nexus-launcher`, `nexus-taskbar`, `nexus-control-center`, `nexus-notifications`
- `nexus-greeter`, `nexus-session`, `nexus-drivers`, `nexus-installer`
