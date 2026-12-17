# Design: the frameworks

- Status: Draft for AppKit; `CoreGraphics`, the text engine and `Appearance` were built in Phase 1 (§2.3–2.5 describe what exists)
- Date: 2026-11-27, updated 2026-11-28
- Depends on: [ADR-0003](../adr/0003-framework-api-shape.md), [PERSONALITY-BRIDGE §3](../PERSONALITY-BRIDGE.md)

## 1. Scope: Jaguar's Cocoa, re-spelled in Swift

The public API covers **Mac OS X 10.2's Cocoa**, spelled the way the modern
Swift-imported macOS SDK spells it. Jaguar's class list is the boundary.
Later additions come in only when an Otorongo app or the personality needs
them, and each is marked with its introducing macOS version in doc comments.

| In (10.2) | Out (later than 10.2, or not Cocoa) |
|---|---|
| `NSApplication`, `NSWindow`, `NSPanel`, `NSView`, `NSResponder`, `NSEvent`, `NSCursor`, `NSScreen` | Bindings & `NSController` (10.3) |
| `NSControl`/`NSCell` and all Jaguar controls: buttons (push, check, radio, bevel, disclosure), `NSPopUpButton`, `NSSlider`, `NSTextField`, `NSSecureTextField`, `NSComboBox`, `NSStepper`, `NSProgressIndicator`, `NSColorWell`, `NSMatrix`, `NSForm`, `NSTabView`, `NSBox`, `NSSplitView`, `NSImageView` | Auto Layout (10.7), `NSStackView` |
| `NSScrollView`, `NSClipView`, `NSScroller`, `NSTableView`, `NSOutlineView`, `NSBrowser` | View-based tables (10.7), `NSCollectionView` |
| `NSMenu`, `NSMenuItem`, `NSStatusBar`/`NSStatusItem`, Services menu | `NSPopover`, `NSTouchBar` |
| `NSToolbar`, `NSDrawer`, sheets (`beginSheet`) | `NSVisualEffectView`, full screen |
| Text: `NSTextView`, `NSTextStorage`, `NSLayoutManager`, `NSTextContainer`, `NSFont`, `NSFontManager`, `NSParagraphStyle`, rulers | TextKit 2 |
| `NSDocument`, `NSDocumentController`, `NSWindowController`, `NSUndoManager` | Versions, autosave-in-place (10.7) |
| `NSOpenPanel`, `NSSavePanel`, `NSAlert`, `NSColorPanel`, `NSFontPanel`, `NSPrintPanel` (spooling to CUPS) | `NSSharingService` |
| `NSImage`, `NSBitmapImageRep`, `NSColor`, `NSBezierPath`, `NSGraphicsContext`, `NSAffineTransform` | `CALayer`-backed views (10.5) |
| `NSPasteboard`, drag and drop (`NSDraggingSource`/`Destination`), `NSWorkspace` | `NSUserNotification` |
| Keyed archiving & **`.nib` loading** (10.2 keyed nibs) — *later phase* | Storyboards, SwiftUI |
| Autoresizing masks (springs and struts) | Constraints |

Everything not in the left column is absent, not stubbed. Using it is a
compile error natively, which is more honest than a runtime log.

## 2. Modules

### 2.1 `OtoPlatform` (internal, C + Swift)

These are thin C shims for what Swift cannot express, kept from ADE:
`cmsg`/`SCM_RIGHTS`, `pdfork`, `kqueue` helpers, `wl_container_of`, listener
trampolines, `sun_path` (104 bytes on BSD), and `sysctl`. There is one
async-signal-safe `Spawn`.

### 2.2 Core services

The toolchain's Foundation already supplies `URL`, `Data`, `Date`,
`NotificationCenter`, `UserDefaults`, `RunLoop`, `Bundle`,
`PropertyListSerialization` and `FileManager`. Otorongo:

- **uses** them where they behave like Jaguar's;
- **needs changes** in three places:
  - `RunLoop` needs fd sources (Wayland, IPC sockets, kqueue watches), so
    AppKit runs one loop;
  - `UserDefaults` must read and write `~/Library/Preferences/<domain>.plist`
    with a kqueue watch for live updates between processes;
  - `Bundle` must understand `.framework` layout under the Otorongo paths.

  **Settled by [spike A](../spikes/A-foundation.md): use the stock Foundation.**
  `DispatchSource` on `.main` serves fds in the main run loop, bundles and
  binary plists work, and preferences stay in the XDG config home, shown as
  `~/Library/Preferences` (ADR-0006 amendment). The analysis that led there:
  these are the toolchain's own types. An extension cannot change where
  `UserDefaults` stores its data, and a wrapper with a different name breaks
  the same-spelling goal. So **ownership is an open decision**, settled in
  Phase 0 spike (a): (1) stock Foundation, with fixes contributed upstream
  (preferred where upstream will take them, for example run-loop fd sources);
  (2) a patched Foundation built from source with Otorongo; or (3)
  Otorongo-owned replacements in a module that shadows those types;
- **adds** `UndoManager`, which the toolchain's Foundation lacks, in its own
  target of `otorongo-text` (amendment of 2026-12-02, [spike
  P5.0a](../spikes/P5-0a-attributed-text.md), [ADR-0003](../adr/0003-framework-api-shape.md)).
  `NSAttributedString` stays stock: an own type with its name can't shadow it
  without making the name ambiguous (option (3) fails for it); how AppKit's
  attribute values avoid the stock crash is decided in the ADR (a private CF-registered base class);
- **adds** what Foundation lacks: `NSDistributedNotificationCenter` (over
  `notifyd`) and the service IPC client (`ServiceConnection`, see
  [SERVICES-IPC-BUNDLES](SERVICES-IPC-BUNDLES.md)).

Spike A ([spikes/A-foundation.md](../spikes/A-foundation.md)) confirmed the
FreeBSD toolchain's Foundation is complete enough:
- `DispatchSource` on `.main` serves fds in the main run loop;
- binary plists and `Bundle` on `.app` layouts work.

So Otorongo uses the stock Foundation. Preferences stay in the XDG config
home and are shown as `~/Library/Preferences`. The aarch64 `Mutex` check
waits for a FreeBSD aarch64 Swift package.

### 2.3 `CoreGraphics`

This is the Quartz 2D API: `CGContext`, bitmap contexts, `CGPath`,
`CGColor`/`CGColorSpace` (device RGB, generic gray, sRGB), `CGImage`,
`CGGradient`/`CGShading`, dashes, clip stack, `saveGState`/`restoreGState`,
blend modes, shadows, transparency layers, and the text matrix (glyph
drawing comes from the text engine). There is a PDF context later, for
printing.

- **Backend v1: cairo + pixman (built in Phase 1).** The backend is private:
  an `internal import CCairo`, so no `cairo_t` reaches the API or the
  `.swiftinterface`.
  - Paths are kept in base space, as Quartz transforms points when they are
    added.
  - One compositing pipeline handles global alpha, shadows (a three-pass box
    blur in C), soft masks and blend modes, and transparency layers reuse it.
  - Contexts over caller memory in non-native layouts (RGBA, gray) are
    mirrored after each operation.
  - Unsupported cases log once.
  - Sibling packages get two SPIs: `_withBackend` (text drawing) and
    `_drawBlurred` (glows and halos).
  - Library evolution was checked on Linux and FreeBSD
    (`tools/check-library-evolution.sh`): an old client survives a change to
    `CGContext`'s private layout.
- **Backend later: GPU.** The compositor already composites on the GPU
  (Quartz Extreme's role). App-side GPU rasterization waits until profiling
  says cairo is the bottleneck.
- **Coordinates**: CG's origin is bottom-left, and so is `NSView` (with
  `isFlipped`). Conversion to Wayland's top-left happens once, at the
  window's backing store.
- **HiDPI**: backing scale is per window (`wp_fractional_scale_v1`), with
  user-space points throughout. Jaguar was 1×, but that should not be baked
  in.

### 2.4 Text system

There is one engine and two faces.

- **Engine (internal, `OtoText`, built in Phase 1):**
  - HarfBuzz shaping at fractional, unhinted advances, and FreeType
    rasterization through cairo-ft;
  - fontconfig discovery, where a substitute never counts as the family asked
    for;
  - fallback by coverage, keeping combining marks with their base;
  - run caching;
  - two FreeType faces per font (ADE HANDOFF §2.6).

  Line breaking (UAX #14, a subset) was built in Phase 5 and bidi (an in-tree
  UAX #9, conformance-tested) in Phase 6 S5; right-to-left text lays out and edits
  by the screen's order (see PHASE6.md, "S5: bidi text" for what is not covered).
- **Editing model**: ADE's `textmodel`, imported as `OtoTextModel` (caret,
  selection, undo, find, grapheme-aware wrap), with its tests and the
  cross-language corpus. Find Previous was fixed. Attributed storage comes
  with `NSTextStorage`.
- **Face 1, Cocoa text system** (Jaguar): `NSTextStorage` →
  `NSLayoutManager` → `NSTextContainer` → `NSTextView`, fonts via `NSFont`,
  and `NSAttributedString` attributes, as Jaguar had them.
- **Face 2, `CoreText`**: added for the personality's D6, using the same
  engine.
- **Fonts**: Lucida Grande is not redistributable. **Noto Sans** takes its
  role (1.4 % mean width error against Jaguar's strings; cap height and
  x-height match), and **DejaVu Sans Mono** takes Monaco's. The owner
  approved both on 2026-11-28
  ([decisions/system-font.md](../decisions/system-font.md)).

### 2.5 `Appearance` (internal)

ADE's theme language with a new runner over `CoreGraphics`
([APPEARANCE.md](APPEARANCE.md)), built in Phase 1. The API is
`Appearance.drawPart(_:state:in:context:)` with a `PartState` (flags, size,
label, parameters, colours). AppKit's cells ask it to draw *parts* ("push
button bezel, default, pulsing at phase φ, in rect r"). They never paint
pixels themselves. That is what makes themes data.

### 2.6 `WaylandClient` (internal)

ADE's `surface` module, adapted:

- registry with version capping against one table;
- xdg-shell toplevel/popup, double-buffered shm and (later) dma-buf;
- seat, xkbcommon keyboard, pointer, touch and tablet;
- data-device for clipboard and DnD;
- `xdg-activation`, presentation and frame callbacks;
- `fractional-scale`, `cursor-shape`;
- the Otorongo protocols when advertised.

AppKit is its only user.

### 2.7 `AppKit`

The important internals:

- **Run loop.** `NSApplication.run()` drives one `RunLoop` with sources for
  Wayland, every service connection, timers and file watches. Events are
  coalesced, then dispatched in order: `sendEvent:` → window → view
  (`hitTest:`) or first responder. The model is single-threaded, on the main
  actor, like Cocoa. Background work uses `DispatchQueue`/async and comes
  back to main.
- **Responder chain.** View → superview → window → window delegate →
  window controller → `NSDocument` → `NSApplication` → app delegate. Menu
  items, toolbar items and keyboard equivalents all resolve through it.
  Validation (`validateMenuItem:`, `validateToolbarItem:`) runs when a menu
  opens, as Jaguar did, and the menu bar asks for it over MenuWire.
- **Selectors natively.** Off Apple platforms Swift rejects `@objc` and
  `#selector` (verified with Swift 6.3.1). `Selector` is a value type wrapping a name. Classes
  register action methods in a per-class table (`@objc`-like declarations,
  generated by the `@Responder` member macro from `@IBAction` methods; macros
  work on FreeBSD 6.4, per spike B). `respondsToSelector:` and `perform` look in that table. Under
  ObjC interop the table goes away and the real runtime does this.
- **Drawing.** `display` → `drawRect:` with a `CGContext` per window backing
  store. Views are not layers: there is dirty-rect invalidation, a
  copy-on-scroll fast path in `NSClipView`, and the window draws once per
  frame callback.
- **Windows.** Each `NSWindow` is an `xdg_toplevel` (panels and utility
  windows too; menus and tooltips are popups). The theme frame (title bar,
  traffic lights, resize corner, toolbar) is drawn **client-side** by AppKit,
  so it is correct under any compositor (ADR-0004). Window geometry is set
  with `xdg_surface.set_window_geometry` so the compositor can draw the
  shadow. Sheets and drawers use `otorongo-window-v1` when present.
- **Menus.** `NSMenu` trees are published as a MenuWire vocabulary. When
  the WindowServer supports `otorongo-menu-v1`, the bar shows them. When it
  does not, `NSApplication` shows an in-window menu strip, and keyboard
  equivalents still work.
- **Documents and undo.** `NSDocumentController`, `NSDocument`
  read/write/revert, the dirty dot in the close button, and per-document
  `NSUndoManager` with grouping and coalescing.
- **Services menu.** Apps declare `NSServices` in `Info.plist`, and `lsd`
  indexes them. Invocation goes through `pbs` (send types to a pasteboard,
  perform, read back), as Jaguar did.

## 3. How an app is built

```
MyApp/
  Package.swift          # depends on Otorongo's AppKit
  Sources/MyApp/main.swift   (NSApplicationMain-equivalent)
  Resources/Info.plist, MyApp.icns, en.lproj/Localizable.strings
```

`swift build`, then `otorongo-bundle` (a SwiftPM plugin or a small tool)
assembles `MyApp.app/Contents/{MacOS,Resources,Info.plist}`. Later:
`ibtool`-free nib loading lets a developer bring a compiled keyed `.nib` from
a Mac.

## 4. Testing

- Unit tests per module: swift-testing for new code, XCTest for imported
  ADE tests. Every test runs in a fraction of a second. A test target for a
  kit with an Apple module name (`CoreGraphics`, `AppKit`) passes
  `-Xfrontend -disable-cross-import-overlays`: swift-testing declares
  cross-import overlays such as `_Testing_CoreGraphics` that exist only on
  Apple platforms.
- **Goldens**: every control in every state, rendered offscreen through
  `CoreGraphics` and pixel-diffed on both platforms. They are frozen only
  after the control passes its reference check against real Jaguar
  ([REFERENCE-SCREENS.md](../REFERENCE-SCREENS.md)). ADE's goldens are not a
  reference.
- **Two-SDK tests**: a folder of small Jaguar-era Swift/AppKit programs that
  must compile and behave the same on a Mac (run by a developer with a Mac;
  no CI requirement) and on Otorongo.
- **Allocation-counter** tests on the layout and draw paths of the
  scrolling views.

## 5. Risks

| Risk | Mitigation |
|---|---|
| ObjC-interop recompile (option A) does not work | Engines stay below the API line; option B is possible (PERSONALITY-BRIDGE §3) |
| FreeBSD toolchain lags upstream | Pin 6.4.0 (packaged Nov 2026); contribute fixes upstream |
| Foundation gaps on FreeBSD | Phase 0 spike; upstream fixes; an Otorongo shim layer as last resort |
| Text engine scope (bidi, CJK input, IMEs) | `text-input-v3` + an input-method protocol in WindowServer; bidi in-tree (UAX #9, built); CJK is post-1.0 |
| AppKit is enormous | The Jaguar boundary; build in the order Otorongo's own apps need it (ROADMAP) |
