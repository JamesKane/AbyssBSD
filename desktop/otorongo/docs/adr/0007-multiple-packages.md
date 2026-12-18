# ADR-0007: several packages; the kits are separate, ABI-stable packages

- Status: **Accepted** 2026-11-27
- Date: 2026-11-27

## Context

ADE was one SwiftPM package with 119 targets, and its toolkit and apps sat in
one module. Otorongo's kits (`CoreGraphics`, the text system, `AppKit`,
later `QuartzCore` and `CoreText`) have more than one consumer:

- Otorongo's own shell and apps;
- third-party apps written by Mac developers;
- the AbyssBSD-Rust personality, which rebuilds the kits alone as Mach-O
  ([PERSONALITY-BRIDGE](../PERSONALITY-BRIDGE.md)).

The owner wants Otorongo broken up into multiple packages, the kits
especially.

## Decision

- Otorongo is a set of SwiftPM packages (listed in
  [ARCHITECTURE §6.1](../ARCHITECTURE.md)): platform, ipc,
  coregraphics, text, appearance, appkit, quartzcore, windowserver,
  services, shell, apps and devtools.
- Kits depend only on lower kits and support libraries, never on the
  WindowServer, services, shell or apps. The WindowServer never depends on
  AppKit.
- Kits are built with library evolution and ship `.swiftinterface` files,
  installed as `.framework` bundles, and versioned with semver. A kit's
  major version changes only for source- or ABI-breaking changes.
- All packages share one repository under `Packages/`, using path
  dependencies, until a kit's API settles. Then it may move out, using URL
  dependencies.
- Each package becomes its own FreeBSD port; `otorongo` is a meta-port.

## Consequences

- There is more `Package.swift` boilerplate and a dev script to build in
  order.
- Cross-package internals need SPI (`@_spi(Otorongo)`) instead of
  `internal`, so the boundary is visible.
- Library evolution has a small performance cost across kit boundaries
  (resilient types). Hot paths stay inside one kit, or use `@frozen` types
  where the layout is genuinely fixed (geometry).
- Phase 1 must confirm that library evolution and `.swiftinterface`
  consumption work on FreeBSD 6.4 for a C-shim-backed kit.
