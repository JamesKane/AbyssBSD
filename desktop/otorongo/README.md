# Otorongo

**The Mac OS X 10.2 Jaguar desktop, rebuilt in Swift on FreeBSD and
Wayland.** It comes with a Cocoa-shaped SDK, and it is built to become the
framework layer of AbyssBSD-Rust's macOS personality.

*Otorongo* is the Quechua word for the jaguar.

This project is at the design stage; no code exists yet.

| Read | For |
|---|---|
| [docs/VISION.md](docs/VISION.md) | who it is for, the commitments, non-goals |
| [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) | processes, framework stack, communication, layout |
| [docs/PERSONALITY-BRIDGE.md](docs/PERSONALITY-BRIDGE.md) | how Otorongo feeds the AbyssBSD-Rust `Abi::Darwin64` personality |
| [docs/design/FRAMEWORKS.md](docs/design/FRAMEWORKS.md) | AppKit, CoreGraphics, the text system, core services |
| [docs/design/WINDOWSERVER-AND-SHELL.md](docs/design/WINDOWSERVER-AND-SHELL.md) | the compositor, protocols, window rules, menu bar, Dock, Finder, loginwindow |
| [docs/design/FOREIGN-APPS.md](docs/design/FOREIGN-APPS.md) | GTK/Qt/X11 apps, global menus, `dbus-bridge` |
| [docs/design/APPEARANCE.md](docs/design/APPEARANCE.md) | Aqua as data |
| [docs/design/SERVICES-IPC-BUNDLES.md](docs/design/SERVICES-IPC-BUNDLES.md) | bootstrap, pasteboard, Launch Services, bundles |
| [docs/REFERENCE-SCREENS.md](docs/REFERENCE-SCREENS.md) | the rule that every screen is verified against real Jaguar, and the reference catalogue |
| [docs/SALVAGE.md](docs/SALVAGE.md) | what to resurrect from ADE's Swift tree |
| [docs/ROADMAP.md](docs/ROADMAP.md) | phases, risks, open questions |
| [docs/PHASE1.md](docs/PHASE1.md) | the detailed Phase 1 plan |
| [docs/adr/](docs/adr/README.md) | decisions |
