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

## Amendment: API versions are not limited (owner, 2026-11-29)

The Jaguar line limits the **visual style**, because Jaguar was that style's
peak. It does not limit developer API: there is no version ceiling. A symbol
is not removed, hidden or avoided because of when Apple introduced it, and
"the Jaguar class list" in decision 1 is not a ceiling. What gets built is
still what the next app needs, spelled as the modern SDK spells it. The
clean-room rules are unchanged: public documentation only.

(An earlier amendment the same day allowed API of the PowerPC era. This one
replaces it.)

## Amendment: attributed strings and undo (owner, 2026-12-02)

Evidence: [spike P5.0a](../spikes/P5-0a-attributed-text.md), run on Linux
(Swift 6.3.1) and the FreeBSD jail (6.4.0).

- **Facts.** The toolchain's `NSAttributedString` crashes when two runs hold
  different instances of a Swift-defined attribute value, unless the value's
  base class is a CoreFoundation-registered one (for example `NSDate`); a
  subclass's derived mutators skip its overrides; and `UndoManager` does not
  exist.
- **Decided (owner, 2026-12-02):** `UndoManager` is ours, in its own target of
  `otorongo-text`. Foundation has none, so the name doesn't clash.
- **A type that shares Foundation's name can't shadow it** without breaking
  Cocoa source: with `import Foundation` and our module both imported, the name
  is ambiguous (checked on both hosts). So an own `NSAttributedString` is
  ruled out by the same-spelling goal. An earlier version of this amendment
  said otherwise, on a test that didn't exercise the type name; it was wrong.
- **Decided (owner, 2026-12-02):** keep the stock `NSAttributedString` and
  give AppKit's attribute value classes a private CoreFoundation-registered
  base class, with `NSTextStorage` overriding every mutator (spike report,
  "What follows", option A). Its known limit: an application's own value
  class used as an attribute value still crashes the stock run array.
- Nothing from Apple's or GNUstep's source is consulted (ADR-0002).
- **Open:** the personality's ObjC face (Phase 8), where the real Foundation's
  type is used and the base-class workaround isn't needed.
