# Otorongo

![Otorongo](./docs/images/panther.png)

**The Mac OS X 10.2 Jaguar desktop, rebuilt in Swift on FreeBSD and
Wayland.** It comes with a Cocoa-shaped SDK, and it is built to become the
framework layer of AbyssBSD-Rust's macOS personality.

*Otorongo* is the Quechua word for the jaguar.

![The Otorongo desktop: the menu bar, the Dock and the Finder's desktop, with System Preferences, Terminal, Activity Monitor and TextEdit open](docs/images/desktop.png)

*A real session, captured by the WindowServer itself (`tools/screenshot-desktop.sh`): menu bar, Dock and Finder desktop, with System Preferences (General), Terminal, Activity Monitor and TextEdit open.*

**Status (2026-12-17):** Phases 0 to 5 are done (the shell, the apps, panels and sheets); Phase 6 (System Preferences and its panes, the login window with PAM, the screen lock, window effects and Exposé, the GTK, icon and cursor themes) is built and in its final checks: see [docs/PHASE6.md](docs/PHASE6.md). Earlier: Phases 0 and 1 ("Pixels") are done; Phase 2
("WindowServer") is complete headless and nested, with its run on real
hardware still open. Otorongo draws Jaguar's Aqua
(`CoreGraphics` on cairo, a HarfBuzz text engine, a theme of draw lists, every
part checked against the Mac OS X 10.2 screenshots), and its WindowServer, a
wlroots compositor in Swift, runs foreign Wayland apps in server-drawn Aqua
frames with Jaguar's shadows, headless and nested. Phase 3 ("AppKit core") is
complete on Otorongo: a Jaguar-era Cocoa app in Swift (`Packages/otorongo-samples`)
runs with AppKit's own Aqua frame and controls, its menus served over MenuWire;
its Mac half of the two-SDK test waits for the owner. The exit checklists are
in [docs/PHASE1.md §12](docs/PHASE1.md), [docs/PHASE2.md §12](docs/PHASE2.md)
and [docs/PHASE3.md §12](docs/PHASE3.md).

## Working in the tree

```sh
tools/dev test                          # every package, in dependency order (Linux)
tools/dev freebsd tools/dev test        # the same in the otorongo-ci jail on abyss-build
tools/dev check                         # SPDX headers
tools/check-library-evolution.sh        # kits survive a library update (ABI check)
tools/fetch-references.sh               # the 10.2 reference screenshots, into ~/.cache
tools/dev bench                         # frame-time benchmarks (C1, C2, allocations); on a quiet or dedicated host
tools/gen-protocols.sh                  # regenerate Wayland protocol code from Protocols/
```

| Path | What |
|---|---|
| `Packages/otorongo-platform` | C shims and Swift wrappers: spawning, fd passing, peer credentials |
| `Packages/otorongo-ipc` | port-shaped IPC framing and the menu model |
| `Packages/otorongo-coregraphics` | **CoreGraphics** (Quartz 2D over a private cairo backend) |
| `Packages/otorongo-text` | the text engine (fonts, shaping, drawing) and the text-editing model |
| `Packages/otorongo-appearance` | Aqua as data: the draw-list runner and the bundled theme (`Sources/Appearance/Themes/Aqua`) |
| `Packages/otorongo-devtools` | `otorongo-refcheck` (reference checks) and `svg2dl` (SVG to draw lists) |
| `Packages/otorongo-appkit` | **AppKit** (Jaguar's Cocoa in the modern SDK's spellings), `WaylandClient`, `OtoRuntime` (`Selector`, `@Responder`) |
| `Packages/otorongo-services` | `bootstrapd` (the session's name service) and the `otomenu` CLI |
| `Packages/otorongo-samples` | sample apps for the two-SDK test (`CurrencyConverter`) |
| `Packages/otorongo-integration` | tests only: real apps under a headless WindowServer, with virtual input |
| `Packages/otorongo-windowserver` | the **WindowServer** (wlroots compositor), its test clients and benches |
| `Packages/otorongo-shell` | `loginwindow` (session leader); the rest of the shell arrives in Phase 4 |
| `Protocols/` | Wayland protocol XML: upstream, wlr and Otorongo's own (`otorongo-shell-v1`) |
| `bench/` | benchmark results (not committed) |
| `Themes/Aqua` | generated `PARTS.md` (every part and its status) and `METRICS.md` (every measured figure) |
| `refcheck/` | reference records, scene recipes, survey notes, tolerances |
| `tools/` | `dev`, CI jail and VM scripts, reference fetch, icon rebuild, survey tools |
| `spikes/` | Phase 0 spike code |

## Documents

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
| [docs/SALVAGE.md](docs/SALVAGE.md) | what was, and will be, resurrected from ADE's Swift tree |
| [docs/ROADMAP.md](docs/ROADMAP.md) | phases, risks, open questions |
| [docs/PHASE1.md](docs/PHASE1.md) | Phase 1: the plan, what each step found, and the exit checklist |
| [docs/PHASE2.md](docs/PHASE2.md) | Phase 2: the WindowServer plan, findings and exit checklist |
| [docs/HANDOFF.md](docs/HANDOFF.md) | where the work stands, what waits on the owner, how to resume |
| [docs/PHASE3.md](docs/PHASE3.md) | Phase 3: the AppKit plan, findings and exit checklist |
| [samples/TWO-SDK.md](samples/TWO-SDK.md) | the two-SDK test: building the sample on a Mac |
| [docs/USER-GUIDE.md](docs/USER-GUIDE.md) | the desktop for someone who used Jaguar: login, menu bar, Dock, Finder, System Preferences, Exposé, lock, installing and building apps |
| [docs/COMING-FROM-COCOA.md](docs/COMING-FROM-COCOA.md) | for a Mac developer: what differs in the source, how to build and run, what is not there, the same source on a Mac |
| [docs/API-COVERAGE.md](docs/API-COVERAGE.md) | the public classes and members, generated from the source by `tools/docs/api-coverage.py`, and what is absent |
| [docs/man/](docs/man/README.md) | `otorongo-bundle(1)`, `open(1)`, `otorongo-session(8)` |
| [docs/spikes/](docs/spikes/README.md) | Phase 0 spike results |
| [docs/decisions/system-font.md](docs/decisions/system-font.md) | the system font study (Noto Sans, DejaVu Sans Mono) |
| [refcheck/README.md](refcheck/README.md) | how screens and parts are checked against the references |
| [docs/adr/](docs/adr/README.md) | decisions |
