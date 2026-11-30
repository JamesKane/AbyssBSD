# otorongo-shell

See [docs/ARCHITECTURE.md §6.1](../../docs/ARCHITECTURE.md) for what this package is and what it may depend on, [docs/design/WINDOWSERVER-AND-SHELL.md §7](../../docs/design/WINDOWSERVER-AND-SHELL.md) for its design, and [docs/PHASE2.md](../../docs/PHASE2.md) (P2.14) for its Phase 2 work: `loginwindow` as the session leader.

Phase 4 adds `MenuBarCore`, the menu bar's logic apart from what it draws:
an application's menus mirrored from MenuWire into `NSMenu`s, calls that never
wait, and tracking across the titles ([docs/PHASE4.md](../../docs/PHASE4.md)
§11). It makes the shell depend on AppKit.
