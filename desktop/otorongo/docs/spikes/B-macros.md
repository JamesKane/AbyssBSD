# Spike (b): macros, swift-testing, and the portable spelling of actions

- Date: 2026-11-27
- Questions:
  1. Do swift-syntax macros build and expand on the FreeBSD toolchain?
  2. Does swift-testing (`@Test`) work there? ADE found its macros missing in
     6.3.x.
  3. What is the one spelling of an action method that works natively (no
     ObjC) and on a Mac?
- Probe: [`spikes/macros`](../../spikes/macros)

## Results

| Check | FreeBSD 15.1 amd64, Swift 6.4.0 | Linux, Swift 6.3.1 |
|---|---|---|
| Package depending on swift-syntax (602..<700) resolves and builds | PASS (22.6 s, clean) | PASS (72 s, clean) |
| Attached member macro expands, and the generated table works | PASS | PASS |
| XCTest | PASS | PASS |
| **swift-testing `@Test`** | **PASS** | PASS |

So the ADE-era caveat "no swift-testing macros on FreeBSD" no longer holds
with 6.4. Otorongo may use swift-testing for new tests, and XCTest stays fine
for imported ADE tests.

## The portable action spelling

This combines spike (c)'s finding with this probe.

- `@objc` and `#selector` are rejected off Apple platforms ("Objective-C
  interoperability is disabled").
- **`@IBAction` compiles natively** (spike c), and on Apple it implies
  `@objc`.
- **`Selector("name:")`** is valid on both. On Apple it is the real `SEL`
  (with a "prefer #selector" warning). Natively it is Otorongo's value type.

The probe's `@Responder` member macro scans a class for `@IBAction` methods
and generates a `@MainActor static let _otoActions: [Selector: (AnyObject,
Any?) -> Void]` table. `sendAction(_:to:from:)` dispatches through it
natively:

```swift
@Responder
final class Controller: NSObject {
    @IBAction func convert(_ sender: Any?) { ... }
}
sendAction(Selector("convert:"), to: controller, from: button)   // works natively
```

On a Mac the same source compiles with `@Responder` expanding to the unused
table. That is the two-SDK shim: **`@IBAction` for declarations,
`Selector("…")` for references, and `@Responder` on the class.** This has not
been compiled on a Mac yet. The Mac half rests on spike (c)'s static evidence
and on documented Swift behaviour.

Note: `@IBAction` methods are main-actor isolated in Swift 6, so the
generated table and `sendAction` are `@MainActor`. That matches AppKit's
threading model.

## Verdict

**Macros are available, and swift-testing is available.** The native action
mechanism is a member macro, not a registration call. ADR-0003 is amended
accordingly ([ADR-0003](../adr/0003-framework-api-shape.md)).
