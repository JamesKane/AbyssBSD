# Otorongo: notes for agents

A Mac OS X 10.2 Jaguar work-alike desktop in Swift on FreeBSD and Wayland.
It is also the foundation for AbyssBSD-Rust's macOS personality. Start with
[README.md](README.md), then [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md).

## Related trees (read-only from here)

- `~/Projects/OS/AbyssBSD/desktop`: ADE, the prior Jaguar-style desktop.
  Rust at HEAD; the Swift version is at commit `e329b0c2^`. See
  [docs/SALVAGE.md](docs/SALVAGE.md).
- `~/Projects/OS/AbyssBSD-Rust`: the target OS. Read
  `docs/macos-personality-design.md` and ADR-0007.
- Scoria (in AbyssBSD-Rust) is a separate personality. Do not design
  against it.

## Rules

ADR-0003 and ADR-0007 are accepted; the others are proposed. Follow them all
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
  on `abyss-build` (`~/.ssh/config`; the host is currently 192.168.0.31). The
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
  (`chrome`, `controls`, `containers`, `icons`); never `all` without reason.
  Freeze goldens only after the part passes its reference check.
- **Generated docs:** `Themes/Aqua/PARTS.md` and `METRICS.md` come from
  `refcheck/parts-*.md` and `metrics-*.md` via `tools/assemble-theme-docs.sh`.
- **Icons** are rebuilt from Tango 0.8.90 (public domain) by
  `tools/icons/build-icons.sh`; edit the mapping or the Aqua pass, not the
  generated `icons/*.dl`.
- **Parallel agents:** give each one its own files (one draw-list file and
  one `tokens/*.plist`), a private theme copy and a private `--scratch-path`.
