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

The ADRs cited below are **Proposed**, not yet accepted. Follow them until
they are amended.


- BSD-2-Clause with SPDX headers. **Never consult GPL code** (Darling
  especially). Do not consult GNUstep or Apple APSL sources until the licence
  policy allows it ([ADR-0002](docs/adr/0002-licence.md)).
- amd64 and aarch64 only. Swift 6.3.x from FreeBSD's `swift6` port, with
  `--build-system native`, and XCTest (not swift-testing).
- Public framework API is ObjC-ready ([ADR-0003](docs/adr/0003-framework-api-shape.md)).
- Standard Wayland protocols first ([ADR-0004](docs/adr/0004-standard-protocols-first.md)).
- No message bus, no `dbus-daemon` ([ADR-0005](docs/adr/0005-no-bus-ports-shaped-ipc.md)).
- **Every screen is verified against the Guidebook Gallery Mac OS X 10.2
  references** before it is done ([docs/REFERENCE-SCREENS.md](docs/REFERENCE-SCREENS.md)).
  ADE's look is not a reference. Never commit the reference images.
- Parse wire and file formats as bytes, never `String`/`Character`.
- Green means green on Linux **and** on FreeBSD.
- Ask before pushing anything.
