# Otorongo: notes for agents

A Mac OS X 10.2 Jaguar work-alike desktop in Swift on FreeBSD and Wayland.
**Resuming? Read [docs/HANDOFF.md](docs/HANDOFF.md) first.**
It is also the foundation for AbyssBSD's macOS personality. Start with
[README.md](README.md), then [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md).

## Related trees (read-only from here)

- `https://github.com/JamesKane/AbyssBSD/tree/7fd8e016698e/desktop`: ADE, the prior Jaguar-style desktop.
  Rust at HEAD; the Swift version is at commit `e329b0c2^`. See
  [docs/SALVAGE.md](docs/SALVAGE.md).
- The repository root (this tree sits at `desktop/otorongo/` in it): the target OS. Read
  `docs/macos-personality-design.md` and ADR-0007 there, and the root `CLAUDE.md`, whose rules apply
  here too (the stricter one wins).
- Scoria is deferred indefinitely (ADR-0041 in the repository root). Do not design
  against it.

## Rules

[docs/adr/README.md](docs/adr/README.md) lists which ADRs are accepted and which are proposed. Follow them all
until they are amended.

- BSD-2-Clause with SPDX headers. **Never consult GPL code** (Darling
  especially). Do not consult GNUstep or Apple APSL sources until the licence
  policy allows it ([ADR-0002](docs/adr/0002-licence.md)).
- amd64 and aarch64 only. Swift 6.4 from FreeBSD's `swift6` package
  (`/usr/local/swift6/usr/local/bin`); swift-testing for new tests.
- Public framework API is ObjC-ready ([ADR-0003](docs/adr/0003-framework-api-shape.md)).
- Several packages under `Packages/`. Kits (CoreGraphics, text, AppKit, …)
  depend only downward and never on the shell, services or WindowServer
  ([ADR-0007](docs/adr/0007-multiple-packages.md)).
- Standard Wayland protocols first ([ADR-0004](docs/adr/0004-standard-protocols-first.md)).
- No message bus, no `dbus-daemon` ([ADR-0005](docs/adr/0005-no-bus-ports-shaped-ipc.md)).
- **Every screen is verified against the Guidebook Gallery Mac OS X 10.2
  references** before it is done ([docs/REFERENCE-SCREENS.md](docs/REFERENCE-SCREENS.md)).
  ADE's look is not a reference. Never commit the reference images.
- Parse wire and file formats as bytes, never `String`/`Character`.
- Green means green on Linux **and** on FreeBSD.
- **Tests run in fractions of a second.** No test may take a second or
  more; no stress or race tests. Argue properties like fork safety in
  comments instead (`COtoPlatform/oto_spawn.c`).
- Ask before pushing anything.

## Working practices

- **CI:** `tools/dev freebsd <cmd>` syncs the tree into the `otorongo-ci` jail
  on `abyss-build` (the alias in `~/.ssh/config` holds its current address). The
  jail is reproducible with `tools/ci/make-jail.sh`. If the host is down,
  `tools/ci/vm/` runs the same checks in a local FreeBSD VM. Power that VM
  off from inside the guest: killing QEMU loses writes.
- **Theme work:** the theme is `Packages/otorongo-appearance/Sources/Appearance/Themes/Aqua`
  (`Theme.plist`, `tokens/*.plist`, `parts/*.dl`, `icons/*.dl`, `Fonts/`).
  Set `OTO_THEME_DIR` to that directory, or to a private copy, so tools read
  it without a rebuild.
- **Reference checks:** `Packages/otorongo-devtools/.build/debug/otorongo-refcheck`
  (`refcheck/README.md`). A difference is only accepted inside a recipe's
  `accepted` region that cites an existing part record; never accept to get a
  PASS without a recorded part deviation.
- **Goldens:** `OTO_GOLDEN_UPDATE=<group>` rewrites one group
  (`chrome`, `controls`, `containers`, `icons`, `appkit`, `banner`); never `all` without reason.
  Freeze goldens only after the part passes its reference check.
- **Generated docs:** `Themes/Aqua/PARTS.md` and `METRICS.md` come from
  `refcheck/parts-*.md` and `metrics-*.md` via `tools/assemble-theme-docs.sh`.
- **Icons** are rebuilt from Tango 0.8.90 (public domain) by
  `tools/icons/build-icons.sh`; edit the mapping or the Aqua pass, not the
  generated `icons/*.dl`.
- **Benchmarks:** `tools/dev bench` runs the frame-contract benches (C1,
  C2, allocations) in release builds, at most 30 s; run it in the jail
  whenever the WindowServer's frame path changes, not on the Linux
  development box, which other work shares (owner, 2026-11-30). Benches are
  not tests: tests stay under a second each.
- **Wayland protocols:** XML lives in `Protocols/`; `tools/gen-protocols.sh`
  regenerates the committed code. Only permissively licensed XML is
  vendored. For `gtk-shell`, write our own BSD-2 XML from the interface's
  facts, copying none of the original's text (ADR-0002, amendments). No KDE
  XML (wlroots implements KDE's server-decoration itself).
- **Sockets:** Unix socket paths are limited to about 108 bytes, so run
  WindowServer experiments with a short `XDG_RUNTIME_DIR` (for example
  under `/run/user/$UID/`), not the scratchpad.
- **The jail is shared:** only one agent at a time may use
  `tools/dev freebsd`; parallel forks stay on Linux.
- **Parallel agents:** give each one its own files (one draw-list file and
  one `tokens/*.plist`), a private theme copy and a private `--scratch-path`.
