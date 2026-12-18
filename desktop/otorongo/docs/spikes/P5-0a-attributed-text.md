# Spike P5.0a: attributed text and undo on the toolchain's Foundation

- Date: 2026-12-02
- Question: can AppKit's text system use Foundation's `NSAttributedString`
  (and `UndoManager`) with AppKit's own objects as attribute values
  ([PHASE5 §3](../PHASE5.md), P5.0a)?
- Probes: [`spikes/attributed-text`](../../spikes/attributed-text) (the broad
  probe, run with Foundation-native values) and
  [`spikes/attributed-text-crash`](../../spikes/attributed-text-crash) (the
  crash, one case per argument).

| Host | Toolchain |
|---|---|
| Linux x86_64 (Fedora) | Swift 6.3.1 |
| FreeBSD 15.1 amd64, jail `otorongo-ci` | swift6 6.4.0 |

## Verdict

**The spike fails for Foundation's `NSAttributedString` used as it is.** An
own type is not a clean fallback (§5: the name can't be shadowed without
breaking Cocoa source), but §6 found a way to keep the stock type. See "What
follows". An own `UndoManager` is needed in any case.

## 1. A Swift-defined attribute value crashes the run array

Adding a second attribute value that is not the *same instance* as a
neighbouring run's value kills the process (`Illegal instruction` in
`__CFBasicHashesAreEqual_block_invoke`, from `CFRunArrayReplace`, from
`addAttribute`). It happens on both hosts, and **whether or not the two
values are equal**:

| Value of the second run | Linux 6.3.1 | FreeBSD 6.4.0 |
|---|---|---|
| `Int`, `String`, `NSNumber`, `NSDate`, `NSArray`, `NSURL` (equal) | ok, coalesce | ok, coalesce |
| the same instance of any class | ok | ok |
| another instance of an `NSObject` subclass, with or without `isEqual`/`hash` (`Plain`, `Valued`, `Loose`) | **crash** | **crash** |
| a Swift struct (`Equatable`, `Hashable`) | **crash** | **crash** |
| `NSValue(range:)` (equal) | **crash** | **crash** |
| `NSObject()` against `NSObject()` | **crash** | no crash, two runs |

The likely cause, not confirmed in the
source: the dictionary compare goes through CoreFoundation's type system, and a
class that isn't registered with it has no equality to call. An `isEqual`
override doesn't help. A forum thread says something like this about plain
subclasses of `NSObject`; no report of this exact crash was found (a search
only; issue
[#4577](https://github.com/apple/swift-corelibs-foundation/issues/4577) has a
related hashing stack, unread).

**Why it matters:** `NSFont`, `NSColor` and `NSParagraphStyle` will be Swift
classes. A program that builds `NSAttributedString(string:attributes:)` for
two adjacent runs with different fonts, which is ordinary Cocoa code, would
crash. This is the two-SDK test's kind of code.

## 2. A subclass's primitives are not what the derived methods call

On `NSMutableAttributedString` subclasses that override `string`,
`attributes(at:effectiveRange:)`, `replaceCharacters(in:with:)` and
`setAttributes(_:range:)`, `append`, `insert`, `deleteCharacters`,
`addAttribute` and `replaceCharacters(in:with: NSAttributedString)` **do not
call the overrides** (log empty, both hosts). Only a direct call to a primitive
does. An `NSTextStorage` built as a subclass that relies on the primitives, as
on a Mac, would miss edits; it would have to override every mutator.

## 3. Absent

- `UndoManager` does not exist (`cannot find 'UndoManager' in scope`, both
  hosts). Apple's `NSUndoManager` behaviour (grouping, action names, redo,
  levels, disabling) is ours to write; it is also what TextEdit's exit needs.
- `AttributedString(NSAttributedString, including:)` doesn't compile (both
  hosts). AppKit doesn't need it.

## 4. What works (both hosts, all PASS, no run loop used)

With Foundation-native values: construction; `attributes(at:)` and
`effectiveRange`; coalescing of equal values (`longestEffectiveRange`);
`replaceCharacters`, `insert`, `deleteCharacters`, `append`, `setAttributes`,
`removeAttribute`, `attributedSubstring`, `beginEditing`/`endEditing`;
`enumerateAttribute(s)` forward, reverse and with `stop`; `copy`,
`mutableCopy`, `isEqual(to:)`; UTF-16 lengths for emoji and combining marks;
`NSRange` ↔ `Range<String.Index>`. A 2000-run, 17k-unit string builds, walks
and takes 200 edits in about 10 ms.

## 5. Shadowing Foundation's name does not work for source compatibility

**Correction (same day).** This section first said shadowing works. The first
test only called an initialiser Foundation's type doesn't have, so overload
resolution hid the clash. Run properly
([`spikes/attributed-shadow`](../../spikes/attributed-shadow), both hosts, same
results):

| Client source | Result |
|---|---|
| `import Foundation` + `import Kit` (Kit declares `NSAttributedString`) | **`'NSAttributedString' is ambiguous for type lookup`** |
| the same, with Kit re-exporting Foundation (`@_exported import`) | ambiguous |
| `import Kit` only, Kit re-exporting Foundation | works |
| `import Foundation` + `import class Kit.NSAttributedString` (scoped, per type) | works |

Cocoa source routinely has `import Foundation` beside `import AppKit`, and a
Mac has no scoped imports. An own type with Foundation's name therefore breaks
the two-SDK rule. **The own-family plan below does not work as first
written.**

## 6. A Swift-defined value works if its base class is CF-registered

A Swift class that subclasses `NSDate` (overriding `isEqual`, `hash` and the
required initialisers) goes through the stock run array on both hosts: equal
values coalesce (`effectiveRange` 6) and unequal ones don't (3). The crash in
§1 is about classes CoreFoundation has no type for, and an `NSDate` base gives
the object one.

## What follows (revised)

Two ways; **(A) was chosen by the owner on 2026-12-02**:

- **(A) Stock `NSAttributedString`; AppKit's value classes share a private
  CF-friendly base** (`NSFont`, `NSColor`, `NSParagraphStyle`, `NSShadow`,
  `NSTextAttachment`, …). No name clash; source is Apple's. Costs: the
  superclass chain differs from Apple's (`NSFont is NSDate` is true; unlikely
  to matter, and the base is not API); `NSTextStorage` must override every
  mutator because derived ones skip overrides (§2) and so can't use a
  primitives-only subclass; and **an application's own value class or struct
  used as an attribute value still crashes** the run array when two instances
  meet (recorded, with a test, as a known limit; apps' custom values are
  rarer than fonts and colours).
- **(B) Own `NSAttributedString` family under another name**, with
  `NSTextStorage` etc. built on it. Source can't be Apple's spelling for the
  type (§5), so Cocoa code that builds attributed strings would need a shim
  or `typealias` per app. Breaks the same-spelling goal; not recommended.

In both: **own `UndoManager`** (Foundation has none, so there is no clash),
with `NSUndoManager` as the ObjC-facing name, driven by the application loop
rather than a Foundation run-loop observer (FreeBSD's spins); **owner:** report
the §1 crash upstream? (outward-facing: not done); the package ruling stands
(`otorongo-text`, own target).
