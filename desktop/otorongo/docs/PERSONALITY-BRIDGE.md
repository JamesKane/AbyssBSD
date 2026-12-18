# Otorongo and the AbyssBSD-Rust macOS personality

- Status: **Draft, foundational.** Every other Otorongo design is checked
  against this one.
- Date: 2026-11-27
- Inputs: AbyssBSD-Rust's
  [`docs/macos-personality-design.md`](../../../OS/AbyssBSD-Rust/docs/macos-personality-design.md)
  (called "the personality design" below), its ADR-0007 (licence), ADR-0018
  (the old Swift ADE) and ADR-0026 (Scoria); the ADE desktop at
  `https://github.com/JamesKane/AbyssBSD/tree/7fd8e016698e/desktop`.

## 1. The relationship in one paragraph

AbyssBSD-Rust runs unmodified FreeBSD 15.x ELF binaries. Otorongo is ordinary
FreeBSD 15.x userland, so **Otorongo runs on AbyssBSD-Rust from day one, as a
native desktop, with no personality at all.** The macOS personality
(`Abi::Darwin64`) is a later, separate thing: unmodified Mach-O programs loaded
by `darwinrun`/`dyld` under `/compat/darwin`, linking against Apple-named
frameworks. The personality design names, but does not staff, the userland it
needs: Tier-1 AppKit/QuartzCore for games (stage D3) and Tier-2
AppKit/CoreGraphics/CoreText/CoreAnimation (stage D6, with its open question
Q4: "worth committing to?"). **Otorongo's frameworks are the proposed answer to
Q4**. In its licence table (§8), the AppKit candidates are GNUstep
(LGPL, unresolved) and Cocotron (MIT, dormant), and a clean-room AppKit under
AbyssBSD-Rust's licence is the gap Otorongo would fill.

So Otorongo is built to be useful twice:

1. **Now**, as a Jaguar-style desktop and a Cocoa-shaped Swift SDK on stock
   FreeBSD (amd64, aarch64), which also runs unchanged on AbyssBSD-Rust.
2. **Later**, as the source of the frameworks inside the Darwin runtime
   bundle, rebuilt as Mach-O with an Objective-C face.

Scoria is deliberately out of scope. Otorongo neither depends on it nor
competes with its tenets; the only point of contact is that both are Wayland
compositors that personality processes may run under (§4).

## 2. What is shared, and what is not

| Personality item (personality design §) | Otorongo component | Shared how |
|---|---|---|
| D3 Tier-1 `AppKit`: `NSApplication` run loop, `NSWindow`/`NSView`, `NSEvent`, `NSScreen`, cursor capture (§7.1) | `AppKit` framework ([design/FRAMEWORKS.md](design/FRAMEWORKS.md)) | Same Swift source. Tier 1 is a strict subset of what Otorongo needs for its own Finder. |
| D3 `QuartzCore`: `CAMetalLayer`, `CVDisplayLink` (§6, §7.2) | `QuartzCore` stub module with display-link over `wp_presentation` / frame callbacks | Display link shared; `CAMetalLayer` is the personality's (Metal→Vulkan is not Otorongo's job). |
| D6 `CoreGraphics` (Quartz 2D) | `CoreGraphics` framework | Same source. Native backend first (cairo), the API is CG's. |
| D6 `CoreText` | `TextEngine` core with two faces: the Cocoa text system (Jaguar) and `CoreText` (later) | Engine shared; the CoreText face is added when the personality needs it. |
| D6 `CoreAnimation` | none in Jaguar scope (CA is 10.5) | A seam in the compositor protocol ([design/WINDOWSERVER-AND-SHELL.md](design/WINDOWSERVER-AND-SHELL.md) §6), not a framework yet. |
| `CoreFoundation`, `Foundation` (§5.2, §8: APSL question) | Native: the toolchain's swift-foundation. `CoreFoundation`-shaped services (run loop, plist, preferences, bundles) as Otorongo modules. | **Not shared directly.** Mach-O apps need an ObjC-bridged `Foundation`; the toolchain's is not. See §3.3. |
| `darwinlaunchd` bootstrap registry (§5.2.5) | `bootstrapd`, Otorongo's name→connection registry ([design/SERVICES-IPC-BUNDLES.md](design/SERVICES-IPC-BUNDLES.md)) | Same *model*: look up a name, get a capability, talk directly. Different transport (Unix socket fd now, Mach send right later). |
| Pasteboard, distributed notifications, Launch Services, menus | `pbs`, `notifyd`, `lsd`, menu service | Same service protocols, behind the transport seam. A Mach-O app and an Otorongo app on one session see one pasteboard. |
| `.app` bundles, manifests, jails (§G5, WINDOWS-GAMES §8) | Real `.app` bundles with `Info.plist` | Same bundle *layout* and `Info.plist` keys, so Launch Services can index both kinds. Jailing is the runtime's job, not Otorongo's. |
| `IOSurface` → `dma-buf` (§4.5) | WindowServer accepts `wp_linux_dmabuf_v1` | Standard protocol; nothing Otorongo-specific. |
| CoreAudio HAL over `sound(4)` (§7.2) | Otorongo's system sounds / volume use `sound(4)` + `mixer(3)` directly | Not shared in v1. Noted as a candidate for a shared `CoreAudio` later. |
| `libobjc`, `dyld`, `libSystem`, Metal, GameController | none | Personality only. |

The rule this table encodes: **share the engines and the service protocols;
do not share binaries or transports.** Every row marked "same source" must
build two ways (§3).

## 3. The hard question: one source, two ABIs

A Mach-O app calls `objc_msgSend(window, @selector(setTitle:), ...)` on a
class registered with the Objective-C runtime under the name `NSWindow`. Swift
on FreeBSD has **no Objective-C interop**: a Swift `class NSWindow` there is a
Swift class, invisible to any ObjC runtime. So how does the same AppKit serve
both?

### 3.1 Options

- **A. Recompile with ObjC interop.** Build the same Swift framework source for
  an Apple target triple (`x86_64-apple-macosx`, `arm64-apple-macosx`) with
  `-enable-objc-interop`, against the personality's `libobjc` (stage D2) and
  its ObjC `Foundation`. Public classes descend from `NSObject` and are marked
  `@objc`, so they become real ObjC classes with Apple's names and selectors.
- **B. Engine + generated facade.** Keep all logic in Swift "engines" with a C
  boundary (`@_cdecl`/`@c`), and generate thin ObjC classes (in ObjC or C)
  for the personality that forward to the engines.
- **C. Separate implementations.** Otorongo's AppKit for native apps; a
  different AppKit for the personality. Share nothing above the drawing layer.

### 3.2 Decision: design for A, keep B possible (ADR-0003, accepted; spike C supports A)

Recorded as [ADR-0003](adr/0003-framework-api-shape.md). In practice:

1. **The public API should be class-based and selector-shaped from the start.**
   Foundation's `NSObject` (the toolchain's Foundation exports one natively) is
   the root of every public framework class; target–action,
   delegates, the responder chain and `validateMenuItem:` work by named
   selectors (a native `Selector` type over a per-class method table on
   FreeBSD, the real `SEL` under interop). No public generics, no public
   protocol-extension-only behaviour, no Swift-only value types where Apple has
   a class. This is the constraint that is cheap now and impossible later.
2. **Spelling follows the Swift-imported macOS SDK** (`NSWindow(contentRect:
   styleMask:backing:defer:)`, `NSButton.title`), restricted to Jaguar's class
   list. That gives the *two-SDK test*: a Swift program using only Jaguar-era
   AppKit should compile on a real Mac and on Otorongo **with one documented
   shim for action declarations**. Swift without ObjC interop (FreeBSD, Linux) rejects `@objc` and `#selector`; verified 2026-11-27 with Swift 6.3.1: "Objective-C interoperability is disabled", so Mac-style
   `@objc func`/`#selector`/`@IBAction` cannot be spelled the same natively.
   The portable spelling of actions is settled by Phase 0 spike (b). It is the
   developer bridge (VISION §3) and a conformance oracle for the personality
   (whose Q5 asks where ground truth comes from).
3. **Engines stay below the API line**: layout, drawing, text, event
   dispatch, hit-testing and the window-server protocol are internal Swift that
   never assumes either class model. If option A fails, these are what option B
   wraps.
4. **The spike is done** ([spikes/C-objc-interop.md](spikes/C-objc-interop.md)).
   A three-class AppKit slice built for `x86_64-apple-macosx` and
   `arm64-apple-macosx` with ObjC interop, using only open-source pieces and
   our own headers, exports real ObjC classes with Apple's names and
   selectors, and an ObjC caller links against it. The evidence is static: no
   ObjC runtime ran it. Its findings amend ADR-0003: `@objc(ExactName)` per
   class, enums in C headers, explicit selector names where Swift's differ,
   and a pinned compiler shared with the macOS stdlib.

### 3.3 Foundation is the sharpest edge

Native Otorongo uses the toolchain's Foundation (swift-foundation /
swift-corelibs-foundation, Apache-2.0), which is not ObjC-bridged. The
personality needs an ObjC `Foundation` (`NSString` as a real class,
toll-free bridged to `CFString`), and that is the APSL-2.0 question (§10 Q1)
it must settle on its own. Otorongo's frameworks therefore:

- use Swift standard types (`String`, `Array`, `URL`, `Data`, `Date`) in their
  public API, exactly as the Swift-imported macOS SDK does, so that bridging
  is the personality's Foundation's job under option A;
- never reach into Foundation internals or depend on `NSString` identity;
- note that on non-Apple platforms the toolchain's Foundation already
  defines `CGFloat`, `CGPoint`, `CGSize`, `CGRect`: Otorongo's `CoreGraphics`
  re-exports those rather than defining its own.

## 4. Standard protocols on the personality path

Personality processes must work under any compositor (Otorongo's WindowServer,
Scoria's `scoriad`, Sway). So, per [ADR-0004](adr/0004-standard-protocols-first.md):

- Everything Tier-1 AppKit needs uses **standard Wayland protocols only**:
  `xdg_shell`, `xdg_decoration`, `wp_presentation`, `wp_linux_dmabuf_v1`,
  `wp_linux_drm_syncobj_v1`, `relative-pointer`, `pointer-constraints`,
  `cursor-shape`, `xdg-activation`, `fractional-scale`, `viewporter`.
- AppKit draws its own Aqua window frames (client-side, as Cocoa does with its
  theme frame). They look right under any compositor.
- Otorongo-only protocols (global menu bar, sheets/drawers, window
  lowering) are **optional enhancements**, probed at run time. Without them
  AppKit degrades: menus render as an in-window strip, sheets become
  centred modal panels. Nothing fails.

## 5. Constraints Otorongo adopts so it is adoptable

- **Licence:** BSD-2-Clause with SPDX headers; MIT inputs keep their headers
  ([ADR-0002](adr/0002-licence.md)). Never consult GPL code: Darling is a hard
  boundary. GNUstep (LGPL) is not consulted until AbyssBSD-Rust settles its
  LGPL policy. Apple's APSL-2.0 sources are not consulted until the
  personality's Q1 is settled. Apple's public *documentation* and public
  headers' declared API shape are the behavioural reference.
- **ISAs:** amd64 and aarch64 only. The personality itself is
  `x86_64`/`aarch64` only, so Swift's missing riscv64 port, which is why ADE
  left Swift, does not block this path ([ADR-0001](adr/0001-swift-amd64-arm64.md)).
- **No message bus**, no `dbus-daemon`, no systemd/logind/PipeWire in the
  session. kqueue, devd, seatd, `sound(4)`, Capsicum.
- **No silent stubs:** an unimplemented framework method logs once and fails
  in its documented way, matching the personality's G7.
- **Runtime feature probing**, never assumption (dma-buf, syncobj timelines,
  protocol versions).

## 6. What Otorongo will not do for the personality

- Mach-O loading, `dyld`, `libobjc`, `libSystem`, Mach IPC, Metal: all
  personality-side.
- Pretend to be macOS 13+ to native apps. Natively, Otorongo is a 10.2-shaped
  SDK. The personality grows the same frameworks toward the macOS version it
  chooses (its Q3); Otorongo's job is to make sure the Jaguar core is the
  right *foundation* for that growth, not to reach it.

## 7. Open questions

1. ~~Option A vs B~~ (§3.2): A, on spike C's static evidence. A run on the
   personality's own libobjc confirms it in Phase 8.
2. Whether `CoreAudio` should be shared (a HAL over `sound(4)` for both), or
   left to the personality.
3. AbyssBSD-Rust's personality design assumes AbyssBSD-authored runtime
   components are Rust (G6, §8). Carrying Swift-built frameworks in the
   runtime bundle needs an amendment there.
4. Whether the personality's runtime bundle should carry Otorongo's
   *services* (`bootstrapd`, `pbs`, `lsd`) as Mach-port speakers, or the
   personality's `darwinlaunchd` should bridge to Otorongo's socket services.
   The default here is the second: one set of services per session.
