# ADR-0003: the framework API is class-based and selector-shaped (ObjC-ready)

- Status: Proposed, pending the Phase 0 ObjC-interop spike
- Date: 2026-11-27
- See: [PERSONALITY-BRIDGE §3](../PERSONALITY-BRIDGE.md)

## Context

Otorongo's frameworks should later serve Mach-O programs under the
AbyssBSD-Rust personality, which call them through the Objective-C runtime by
Apple's class names and selectors. Swift on FreeBSD has no ObjC interop.
There are three options: (A) recompile the same Swift source for an Apple
triple with `-enable-objc-interop`; (B) generate an ObjC facade over Swift
engines; (C) build two separate implementations.

## Decision

Design for **A** and keep **B** possible:

1. Public classes descend from Foundation's `NSObject` (exported natively by
   the toolchain's Foundation), and use Apple's
   names and the Swift-imported SDK's spellings, within the Jaguar class
   list.
2. Target–action, delegates, the responder chain and validation work by
   named `Selector`. Natively, a selector is a per-class method table; under
   interop it is the real `SEL`.
3. Public API avoids anything `@objc` cannot express: public generics on
   classes, protocol-extension-only behaviour (ADE HANDOFF §2.11), and
   Swift-only value types where Apple has a class.
4. Engines (layout, drawing, text, event routing, Wayland) live below the
   API line, and assume neither class model.
5. A Phase 0 spike builds a three-class slice for `x86_64-apple-macosx`
   with ObjC interop against a stand-in runtime, and calls it from a C
   Mach-O.

## Consequences

- Some Swift idioms are not available in public API. Internal code is free.
- The *two-SDK test* (the same Jaguar-era Swift source builds on a Mac and on
  Otorongo) becomes possible, with one documented shim for action
  declarations: Swift without ObjC interop (FreeBSD, Linux) rejects `@objc` and `#selector`; verified 2026-11-27 with Swift 6.3.1: "Objective-C interoperability is disabled". It is adopted as a
  conformance check.
- If the spike fails, B is taken. The API does not change, and a facade
  generator is added in Phase 8.
