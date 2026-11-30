# ADR-0003: the framework API is class-based and selector-shaped (ObjC-ready)

- Status: **Accepted** 2026-11-27, with the Phase 0 and Phase 1 amendments below.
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

## Amendment after Phase 0 (2026-11-27)

Evidence: [spike C](../spikes/C-objc-interop.md) (static evidence only;
nothing ran on a real ObjC runtime) and [spike B](../spikes/B-macros.md).

- **Option A works** for x86_64 and arm64 Apple triples, using only open
  source plus Otorongo's own clean-room headers. Option B (a `@_cdecl`
  facade) also builds, so the fallback is real.
- Each public class carries `#if OTO_OBJC @objc(ExactName) @objcMembers
  #endif`. That is the only `#if` a class needs, and the explicit name keeps
  the runtime name unmangled.
- **Actions**: declare them with `@IBAction`, which compiles natively and
  implies `@objc` on Apple. Refer to them with `Selector("name:")`, never
  `#selector`. Native dispatch comes from the `@Responder` member macro
  (spike B), not from a registration call.
- **Enums and option sets** that cross the API live in C headers
  (`NS_OPTIONS`/`NS_ENUM` in swift-corelibs' C form), because `@objcMembers`
  silently drops members whose types are Swift option sets.
- **Selector names**: where Swift naming differs from Cocoa's selector
  (`isHidden` would export `setIsHidden:`), the member carries an explicit
  `@objc(setHidden:)` under the same `#if`.
- **Strings**: `String` members are exported only with an ObjC Foundation
  that can bridge to `NSString`, which ties the ObjC face to the
  personality's Foundation (and its APSL decision).
- **Concurrency**: `@MainActor` entry points need the Swift concurrency
  runtime, with a main executor tied to the run loop, in the personality.
- **Toolchain coupling**: the compiler must match the macOS stdlib's binary
  modules exactly, so the personality's build pins one Swift version for
  both sides.

## Amendment after Phase 1 (2026-11-28)

The rule on enums and option sets above is for classes with an ObjC face.
CoreGraphics is not one: Apple's CoreGraphics is a C API of opaque
references, with no `@objcMembers` to drop anything. So:

- CoreGraphics' enums and option sets (`CGBitmapInfo`,
  `CGGradientDrawingOptions`, `CGBlendMode`, `CGLineCap`, …) stay Swift
  types for now. They carry **Apple's raw values exactly**, so that the
  values on both sides match bit for bit.
- When the personality needs a C face for CoreGraphics, it declares
  `CF_ENUM`/`CF_OPTIONS` headers with those same values and converts at the
  boundary by raw value. The headers are written then, not now.
- AppKit and Foundation-level enums that cross an `@objcMembers` class
  still follow the Phase 0 rule and live in C headers.

## Amendment: PowerPC-era API is allowed (owner, 2026-11-29)

The Jaguar line is about **visuals**, not developer API. API from the PowerPC
era (Mac OS X 10.0 through 10.5 Leopard) is not forbidden, and a symbol is not
removed or avoided only because it is newer than 10.2. "The Jaguar class list"
in decision 1 is no longer a ceiling. What gets built is still what the next
app needs.

This amendment removes nothing and sets no rule about later API. The modern
SDK's Swift spellings that decision 1 and the two-SDK test rely on stay. The
clean-room rules are unchanged: public documentation only.
