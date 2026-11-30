# Phase 3: AppKit core

- Status: **Complete on Otorongo, 2026-11-28; the Mac half of the two-SDK test (exit criterion 3) waits for the owner's run.** See §12.
- Date: 2026-11-28
- Roadmap entry: [ROADMAP.md](ROADMAP.md) Phase 3
- Depends on: [PHASE2.md](PHASE2.md) (the WindowServer, test clients, live
  reference checks), [FRAMEWORKS §2.6–2.7](design/FRAMEWORKS.md),
  [SERVICES-IPC-BUNDLES §2–3](design/SERVICES-IPC-BUNDLES.md),
  [ADR-0003](adr/0003-framework-api-shape.md) (API shape, both amendments),
  [spikes B and C](spikes/README.md) and
  [the selector decision](spikes/selector-decision.md)

## 1. Goal

At the end of Phase 3, **a Jaguar-era Cocoa app written in Swift runs on
Otorongo**:

- `AppKit` exists as a kit, in Jaguar's classes and the modern SDK's
  spellings: `NSApplication` and its run loop, `NSWindow` with a
  client-side Aqua frame, `NSView`, `NSResponder` and the responder chain,
  `NSEvent`, target–action through `Selector` tables, and the controls a
  small app needs (push, check and radio buttons, text fields, sliders,
  pop-up buttons, boxes).
- `NSMenu` trees are published over MenuWire and found through
  `otorongo-menu-v1`, and key equivalents work.
- `bootstrapd` is the session's name service.
- A Currency Converter-style sample passes the **two-SDK test**: the same
  source builds on a Mac and on Otorongo, with only the documented action
  shim, and behaves the same.

The menu bar, Dock and Finder are Phase 4; documents, scroll views, tables
and `NSTextView` are Phase 5.

### 1.1 Exit criteria

"Both hosts" means Linux and the FreeBSD 15.1 amd64 jail, as before.

1. The new packages build and test with `tools/dev test` on both hosts;
   every test stays under a second.
2. The sample app (§9) runs under the WindowServer headless on both hosts
   and nested on Linux. Driven by virtual input, it converts a value, and
   its menu commands and key equivalents work.
3. **Two-SDK test**: the sample's source builds and runs on a Mac (owner,
   P3.0b) and on Otorongo from the same files; the only difference allowed
   is the documented action shim (ADR-0003 Phase 0 amendment).
4. **Reference checks of real AppKit windows**:
   - AppKit draws the `aboutgui` panel from a real `NSPanel` with real
     views and an `NSButton`, and it passes a live reference check with the
     frame, button and shadow unmasked (text masked as in Phase 1). Its
     grey lights and missing grow box come from the window's style mask,
     so the `live-window-state` acceptances that `aboutgui-live` needed in
     Phase 2 are gone.
   - Every control in §2 renders through AppKit, in a live window, equal to
     its Phase 1 reference crop (`otorongo-refcheck` part checks).
   - The Preferences scenes (`timedate-1` and the rest) need tabs, a
     stepper and the Preferences toolbar, which are Phase 5–6 classes; they
     are rebuilt from AppKit then.
5. A window's frame (title bar, traffic lights with hover, pressed and
   inactive states, grow box) is drawn client-side and behaves as the
   WindowServer's does for foreign windows (move, grow-box resize, close,
   minimise, zoom).
6. MenuWire: the sample's menus are described, validated on open,
   activated and refreshed through the MenuWire service, by a test client
   standing in for the Phase 4 menu bar, found through `otorongo-menu-v1`'s
   address.
7. `bootstrapd`: services check in and are looked up through it.
   **System names** can be claimed only by a process `loginwindow` started
   under that name; **per-process names** (`menus.<bundle id>.<pid>`) only
   by the process whose pid they carry. A service learns its client's
   credentials from `bootstrapd`, not from the connection (§8, P3.7). AppKit
   still works without `bootstrapd` and without `otorongo-menu-v1`.

## 2. Scope

**In:**

- `WaylandClient` (internal), from ADE's `surface`;
- `AppKit`: application, run loop, windows, views, responders, events,
  cursors, screens, colours, fonts, images (offscreen), `NSGraphicsContext`,
  `NSBezierPath`, `NSAffineTransform`, controls and cells listed in §1,
  key-view loop, focus rings, default and cancel buttons, menus and menu
  items, alerts only if the sample needs one (no);
- `Selector`, the action-table macro (`@Responder`) and its runtime;
- MenuWire (from ADE, `GtkMenuAddress` dropped), the `otomenu` CLI, and
  `otorongo-menu-v1` (client and WindowServer sides);
- `bootstrapd`, with `loginwindow` starting it first;
- `otorongo-bundle`'s first form: assemble `Foo.app` from a SwiftPM build;
- the sample app and the two-SDK checklist.

**Out:**

- the menu bar, Dock, Finder, `lsd`, `pbs`, `notifyd` (Phase 4). The
  pasteboard in Phase 3 is the Wayland selection, directly (text only);
- `NSScrollView`, `NSTableView`, `NSTextView`, documents, undo, panels,
  sheets, drawers, `otorongo-window-v1` (Phase 5);
- `.nib` loading (a later phase), printing, a PDF context;
- input methods beyond plain text input (`text-input-v3` comes with
  `NSTextView` in Phase 5);
- the ObjC face (Phase 8). The `#if OTO_OBJC` attributes are written from
  the start (ADR-0003), but nothing builds with them on.

## 3. Before anything is imported

**Settled by the owner on 2026-11-28:** all three as proposed. `bootstrapd`
is a name service with credential-carrying look-up, two name spaces and the
runtime-directory fallback (P3.0a); the owner runs the action-path probe on a
Mac at the start of the phase and the sample at the end (P3.0b; the probe is
`samples/action-probe`). **First Mac run (2026-11-28, macOS 27.2, Swift 6.4):**
it built (only the expected `#selector` warnings), then aborted on the probe's
own wrong assumption: `sendAction(_:to:from:)` with an **explicit** target
sends unchecked, so an unknown selector raises `NSInvalidArgumentException`;
only a **nil** target searches the responder chain and returns false. The
probe now checks `responds(to:)` and a nil-target send instead, and AppKit
follows Cocoa here (selector-decision note point 5 corrected). **Second run:
PROBE OK** (exit 0): `performClick` reaches `convert:` with an `NSButton`
sender, explicit `sendAction` reaches `convert:` and `revertWithSender:`,
`responds(to:)` answers both ways, a nil-target unknown action returns false;
only the expected `#selector` warnings. The two-SDK action shim
(`@IBAction` + `Selector("…")` + `@Responder`) is proven on a plain `NSObject`
controller on Apple's toolchain. no on-screen menus in
Phase 3 (P3.0c).

| # | Item | Owner | Why |
|---|---|---|---|
| P3.0a | **`bootstrapd`'s shape.** Proposed: a name service only, never relaying traffic or keeping message state (SERVICES §2, ADR-0005). **Check-in**: a service registers a name and keeps a connection to `bootstrapd`. **Look-up**: `bootstrapd` makes a socket pair, sends one end to the service together with the **client's credentials** (taken from the client's own connection to `bootstrapd`, which is the only place they are true; Phase 2 showed a passed descriptor carries the connector's), and returns the other end to the client. **Two name spaces**: system names, claimable only by a process `loginwindow` started under that name; per-process names (`menus.<bundle id>.<pid>`), claimable only by the process whose pid they carry. **Without `bootstrapd`** (nested runs, tests, another compositor): services listen on `$XDG_RUNTIME_DIR/otorongo/<name>.sock` (ADE's convention) and clients connect there, with peer credentials from the socket. On-demand start from LaunchAgents plists comes in Phase 4. | owner | New design: ADE had no broker on purpose. |
| P3.0b | **The two-SDK test needs a Mac, early.** Exit criterion 3 has a Mac half. Proposed: at the **start** of the phase the owner builds a ~40-line probe on a Mac (an `NSObject` controller with `@IBAction func convert(_ sender: Any?)`, a button whose target and `Selector("convert:")` reach it), so the action path the sample relies on is proven on both toolchains before AppKit is built on it; at the end the owner runs the sample from `samples/TWO-SDK.md`. Spike B proved only a `Responder`-rooted class, and the sample's controller is a plain `NSObject` subclass. CI covers the Otorongo half. | owner | Nobody else can run it. |
| P3.0c | **Menus before the menu bar.** SystemUIServer is Phase 4, so in Phase 3 nothing shows an app's menus on screen. Proposed: no on-screen menus in Phase 3; the menus are tested through MenuWire by a test client (exit criterion 6), and key equivalents work. The in-window menu strip FRAMEWORKS §2.7 mentions, for compositors without `otorongo-menu-v1`, is deferred to Phase 4 alongside the bar it stands in for. | owner | Avoids building a non-Jaguar strip first. |

**Clean room.** From this phase on the rule bites: AppKit's API shape comes
from Apple's **public documentation** and the modern SDK's published Swift
spellings only, never from Apple headers or source, GNUstep (ADR-0002), or
any other AppKit reimplementation unless `LICENSES.md` or an ADR clears it
first. Every class and method the sample uses is checked against the
documentation for existing both in Jaguar and in today's SDK, not from
memory. Every fork brief repeats this.

## 4. Where the code comes from

From ADE at `381a0bc4` (the last Swift commit).

| ADE | Lines | Use |
|---|---|---|
| `de/surface`: Display, Window, Keyboard, Clipboard, Popup, Activation | 2.5 k | **Adapt** into `WaylandClient`. Fix: a listener is allocated per frame callback and never freed (Window:476, Popup:246); scale is recomputed only for the first window. Add what ADE never had: `xdg_decoration` (ask for client-side), `fractional_scale` + `viewporter`, `cursor_shape`, compositor v6, presentation feedback where the frame clock needs it. |
| `de/surface`: MenuBarFocus | 206 | Phase 4 (the bar's side). |
| `de/surface`: LayerSurface, ForeignToplevels, Screencopy, DisplayConfigurator, SessionLock, IdleNotify | 1.4 k | Phase 4–6 (shell and preferences). |
| `de/cwayland`, `cabyssprotocols` | small C | Keep the shm helper; client protocol code from `Protocols/` (P2.1's generator). |
| `de/menuwire` (Wire, Service, Client) | 585 | **Keep**, renamed MenuWire; drop the D-Bus `target:` parameter; service names through `bootstrapd`. |
| `de/menumodel` | 280 | Already in `OtoIPC` (Phase 1). Drop `GtkMenuAddress` here or in Phase 4. |
| `de/abyssmenu` | 124 | Keep as the `otomenu` CLI. |
| `aqua/AquaMenu.swift` | 302 | **Adapt** as `NSMenu` tracking (rows, stepping, submenus, Escape, deepest-menu keys). |
| `aqua/Commands.swift` | 147 | Key-equivalent matching rules (Caps Lock ignored, Shift folded into the character). |
| `aqua/Scene.swift`, `AquaWindow.swift`, `Widgets.swift`, `TextView.swift` | 2 k | **Behaviour spec only** (hit rules, focus order, key handling, caret blink). ADE has no view tree, responder chain or target–action, so nothing structural is imported. |
| `abyss/tests/live-*.sh` | | Specs for the live tests, rewritten as fast in-process tests. |
| `protocols/abyss-menu-v1.xml` | 193 | `otorongo-menu-v1`: `set_address` only; `focused` and `force_quit` already live in `otorongo-shell-v1`. |

**Spikes:** `spikes/macros` (`@Responder`, `ActionKit`'s `Selector`) and
`spikes/objc-interop` (the `#if OTO_OBJC` attribute pattern), per the
selector decision note.

## 5. Packages

Following ADR-0007, kits depend only downward:

| Package | Products | Depends on |
|---|---|---|
| `otorongo-appkit` | `AppKit` (public, library evolution), `WaylandClient` (internal SPI), `OtoRuntime` (`Selector`, action tables; the lowest module AppKit's classes see), `AppKitMacros` (the `@Responder` macro, build time) | platform, ipc, coregraphics, text, appearance, swift-syntax |
| `otorongo-ipc` | gains the `MenuWire` library and the `bootstrapd` client | platform |
| `otorongo-services` | `bootstrapd` (first service), `otomenu` CLI | platform, ipc |
| `otorongo-shell` | `loginwindow` gains: start `bootstrapd` first | ipc |
| `otorongo-devtools` | gains `otorongo-bundle` | (as before) |
| `otorongo-samples` | the sample app, built against the public `AppKit` only | appkit |

**Integration tests** that need both AppKit and the WindowServer (an app
under a headless WindowServer) live in a test-only package,
`otorongo-integration`, so neither kit depends on the WindowServer. It runs
the WindowServer as a process, as `loginwindow` does.

## 6. Workstream A: the client side of Wayland

### P3.1 `WaylandClient`

- Adapt `Display`, `Window`, `Keyboard`, `Clipboard` (text), `Popup`,
  `Activation`. Listener rules carried over (HANDOFF §2.2, §2.3, §2.57,
  §2.99, §2.117); one listener per type, not per frame.
- Run-loop integration: the display fd is a `DispatchSource` on the main
  queue (spike A), with `prepare_read` and flush done around each turn of
  the main run loop (§2.14, §2.18), and key repeat on a timer source.
  **Built and tested first:** one run loop serving Wayland, a socket and a
  timer together, including a request made with no incoming event (a
  timer-driven commit) and how it reaches the compositor. Find out how this
  Foundation flushes such requests (a before-waiting observer may not
  exist); don't assume it.
- Asks for client-side decorations (`xdg_decoration` mode `client_side`)
  and sets `xdg_surface.set_window_geometry` to the frame, so the
  WindowServer draws only the shadow.
- Scale: integer `preferred_buffer_scale` and `fractional_scale` with
  `viewporter`; every window and popup rescales.
- Cursors through `cursor_shape` (the WindowServer draws Aqua pointers).
- Tests (each under a second) run against the WindowServer started
  headless by the integration package, and pure ones (keymap, repeat
  timing, configure state) in-process.
- **Done 2026-11-28** (Linux; FreeBSD with the merge).

  **Run-loop findings** (`wc-runloop-probe`, run by the live tests):
  - One Foundation main run loop serves the Wayland connection (a
    `DispatchSource` read source on `.main`), another socket and timers
    together; a timer-driven redraw is committed and shown.
  - **A request made outside an event handler is not sent by anything
    unless it is flushed.** A raw `wl_display_sync` from a timer, with no
    flush, was answered 4 ms later with the hook below and **never** without
    it (0.7 s run).
  - **swift-corelibs-foundation has `CFRunLoopObserver`**
    (`CFRunLoopObserverCreateWithHandler`, activity `.beforeWaiting`,
    common modes): that is the hook. Before each sleep `Display` dispatches
    queued events (a nested round trip can leave some without making the
    descriptor readable again) and flushes. `WaylandClient`'s own requests
    also flush themselves, so nothing depends on the hook alone.
  - **`Timer(timeInterval:repeats:block:)` fires at once on this
    Foundation**, ignoring the interval (Linux, Swift 6.3.1; FreeBSD not yet
    checked). `Timer.scheduledTimer(withTimeInterval:…)` and
    `Timer(fire:interval:repeats:block:)` honour it. AppKit's own timers
    (caret blink, the default button's pulse, key repeat) must not use the
    first; key repeat here is a `DispatchSourceTimer`.

  **What was imported and changed** (from ADE `surface` at `381a0bc4`):
  - `Display` (connection, globals capped by `versionCaps`, input routing by
    surface, key repeat), `Window` (now `Surface` + `Toplevel.swift`),
    `Popup`, `Keyboard`, `Clipboard` (text; drag and drop refused until
    Phase 5), `Activation`.
  - **The per-frame listener leak is gone:** listener structs are shared
    per type (`Listeners`), the object travelling as `data`; a test draws 20
    frames and checks no listener was allocated.
  - **Every window and popup rescales** on output changes. Scale is
    fractional (`wp_fractional_scale_v1` + `wp_viewporter`, pixels rounded
    half up) when offered, else `preferred_buffer_scale` (wl_compositor v6),
    else the outputs' maximum.
  - **A release now retries a waiting redraw:** with both buffers busy and
    no frame in flight, ADE's redraw waited for a frame callback that never
    came.
  - The configure sequence is `ConfigureState`, key repeat
    `RepeatSchedule`, and the scale arithmetic `SurfaceScale`: pure, tested
    values.
  - New: `xdg_decoration` asking for client-side frames, window geometry
    set to the whole surface, `cursor_shape` (`Display.setCursor`),
    `KeyEvent.unmodifiedText` and `isRepeat` for `NSEvent`.
  - Client protocol code is generated into `CWaylandProtocols` from
    `Protocols/upstream` and the new `Protocols/appkit` (fractional scale,
    viewporter, cursor shape and tablet v2, which cursor shape names).
  - Dropped: the menu bar's focus, layer shell, foreign toplevels,
    screencopy, output management, session lock, idle notification, jails,
    islands.

  **The API NSWindow attaches to** (AppKit-agnostic): `Display(socket:)`,
  `attachToMainRunLoop()`, `pump(timeoutMs:)` for tests, `keyWindow`,
  `setCursor(_:)`, `clipboard`, `onDisconnect`; `Window(display:title:
  appID:width:height:delegate:)` with `WindowDelegate` (render into a
  premultiplied BGRA `PixelBuffer`, pointer enter/leave/move/button/axis,
  `KeyEvent` with repeats, keyboard focus, `windowDidRenderFrame`,
  `windowShouldClose`, `windowDidConfigure(change:)`,
  `windowScaleChanged`), `setNeedsDisplay`, `setTitle`, `setSize`,
  min/max size, `beginMove`, `beginResize(.bottomRight)`, `setMaximized`,
  `minimize`, `activate`, `close`, `openPopup(anchor:…)`; `Popup` with
  `PopupDelegate`, `openSubmenu`, `close`.

  **Tests:** 25, in 0.22 s on Linux: keymap, repeat, configure and scale
  (pure), and against a headless WindowServer run as a process (skipped,
  visibly, when it isn't built; `tools/dev` now builds the WindowServer
  before AppKit): the run-loop probe, a window configured and shown, frame
  pacing with no per-frame allocation, close and reopen, a popup shown or
  dismissed and torn down, losing the compositor.

  **Found in the WindowServer (not fixed here):** it answers `server_side`
  to every `xdg_decoration` request, so an AppKit window gets the server's
  frame as well as its own. The WindowServer must honour `client_side`
  (recorded as a known issue in `LiveTests`).

  **Deferred:** clipboard tests (setting the selection needs a real input
  serial: comes with virtual input in the integration package), keyboard
  and pointer routing tests against the compositor (same), drag and drop
  (Phase 5), text-input v3 (Phase 5), presentation feedback (not needed
  yet: frame callbacks pace drawing).

  **Test counts on the two hosts:** FreeBSD's toolchain (6.4) reports each
  test target separately ("25 tests in 5 suites", then two one-test
  suites); Linux's (6.3.1) reports them together ("27 tests in 7 suites":
  WaylandClient's 25 plus the OtoRuntime and AppKit skeleton suites). The
  same tests run on both; no test is platform-gated.

## 7. Workstream B: `AppKit` core

### P3.2 Runtime: `Selector`, actions, `NSObject`

- `Selector` (ActionKit's: `Sendable`, `Hashable`, string literal) in
  `OtoRuntime`; the per-class action table generated by `@Responder` from
  `@IBAction` methods, merged with the superclass's, cached per class;
  `responds(to:)` and `perform(_:with:)` on `NSResponder` (Foundation's
  `NSObject` can't be extended with stored state, so the table hangs off
  `NSResponder` and a protocol for other targets).
- Selector spelling as Swift spells it for Objective-C (`f:`,
  `fWithSender:`), checked by tests against spike C's evidence.
- `#if OTO_OBJC @objc(Name) @objcMembers #endif` on every public class
  from the start; enums and option sets that cross an `@objcMembers` class
  go in C headers (ADR-0003 Phase 0 amendment).
- **Done 2026-11-28** (Linux). `OtoRuntime` holds `Selector`,
  `ActionTarget` and the `Actions` lookup (cached per class);
  `AppKitMacros` holds `@Responder`, from spike B. **Plain `NSObject`
  targets**: a class can't override a table its superclass doesn't
  declare, and Foundation's `NSObject` can't be given an overridable
  member. So `@Responder` has two roles and the compiler tells both which
  conformances are missing (`conformingTo`). Where `ActionTarget` is
  missing (a plain `NSObject` subclass, or a class with no superclass), the
  extension role adds it and the table is a root `class var`; otherwise the
  table overrides and merges the superclass's. `open` classes get `open`
  tables, so apps can subclass AppKit's. **Unknown actions match Cocoa**,
  corrected by the owner's Mac run of `samples/action-probe` (macOS 27.2):
  an explicit target without the action traps with "unrecognized selector
  … sent to …" (`Actions.send`), as Cocoa raises; only a nil target
  searches the responder chain and may return false. `Actions.deliver`
  reports either outcome without trapping (selector-decision point 5 is
  corrected). Six tests: spelling, a plain `NSObject` target, a class with
  no superclass, inherited and replaced actions, typed senders, unknown
  actions.

### P3.3 Application, run loop, events

- `NSApplication`, `NSApp`, `NSApplicationMain`-equivalent, the delegate,
  `run()`/`stop(_:)`/`terminate(_:)` (with `applicationShouldTerminate`).
  One main `RunLoop`, with Wayland, service sockets and timers as sources;
  `@MainActor` throughout, as the modern SDK declares it.
- `NSEvent`: mouse (down, up, dragged, moved, entered/exited later),
  key (characters, charactersIgnoringModifiers, keyCode, modifierFlags,
  isARepeat), scroll wheel, app-defined; `sendEvent:` → window → view or
  first responder.
- `NSScreen`, `NSCursor` (set via cursor-shape).
- **Done 2026-11-28** (Linux). `NSApplication` (shared, delegate with
  default implementations natively, `run`/`stop`/`terminate` with the
  delegate's reply, `postEvent` and `nextEvent(matching:until:inMode:dequeue:)`,
  `sendEvent`, `sendAction`/`target(forAction:to:from:)` searching the key
  window's chain, its delegate, the main window's, the app and its
  delegate), `NSEvent` (Cocoa's factories and fields; characters asked of
  a non-key event trap as Cocoa raises), `NSScreen`, `NSCursor` (records
  the cursor-shape name for the backend), `NSGraphicsContext`, a small
  `NSColor`. **The enums and option sets are C** (`CAppKit.h`, Apple's
  documented values) with the modern SDK's nested names as typealiases
  (`NSEvent.EventType`, `NSWindow.StyleMask`, …). **Run loop finding:** the
  main actor's thread is not always `RunLoop.main`'s. Once `dispatchMain()`
  has run (an async main, swift-testing), the main queue runs on another
  thread, `RunLoop.main` can't be run from it and its timers never fire.
  AppKit therefore runs `RunLoop.current` from main-actor code, and
  schedules its own work (event drains, deferred display, `stop`) as
  zero-delay timers, which wake a sleeping loop and make
  `run(mode:before:)` return; run-loop blocks do neither. With interface
  verification on, AppKit's interface failed to find its own C module, so
  only verification is off (`-no-verify-emitted-module-interface`); a client
  gets the module map with the interface. `tools/check-library-evolution.sh`
  still covers CoreGraphics only: AppKit's macros and C module make a
  hand-built copy expensive.

### P3.4 Windows and views

- `NSWindow` (and `NSPanel`): one `xdg_toplevel` each; content view;
  frame and content rects in Cocoa's bottom-left coordinates;
  `makeKeyAndOrderFront`, `orderOut`, `close`, `miniaturize`, `zoom`,
  `performClose`, the key and main window, the window delegate; the
  **style mask** (titled, closable, miniaturizable, resizable), which decides
  which lights are live and whether the grow box is drawn.
- **Window position is a deviation.** A Wayland client can neither read
  nor set its global origin. `frame.origin` reports where the window was
  asked to be (or the origin of the screen), `setFrameOrigin` and
  `center()` are remembered and passed on as a placement hint where a
  protocol allows (`otorongo-window-v1` in Phase 5), and the two-SDK test
  excludes positions from "behaves the same". The deviation is recorded,
  not silently stubbed.
- **The theme frame, client-side**, drawn with `Appearance` exactly as the
  WindowServer's frame art (shared by moving `FrameArt`/`FrameMetrics` from
  the WindowServer package down into `Appearance`, so one implementation
  draws both, as ADE did with AquaDraw's chrome). Move by the title bar,
  resize by the grow box, the lights with hover, pressed and inactive.
- `NSView`: frame, bounds, flipped, subviews, `hitTest:`, `drawRect:` with
  a `CGContext` (`NSGraphicsContext.current`), `setNeedsDisplay(_:)`,
  dirty-rect invalidation and one draw per frame callback (§2.11),
  autoresizing masks (springs and struts), tracking areas later.
- The responder chain of FRAMEWORKS §2.7, first responder, key-view loop
  (Tab, Shift-Tab), focus rings, default (Return) and cancel (Escape)
  buttons, `performKeyEquivalent:`.
- **Testing without a compositor:** `NSWindow` sits on a small backend
  protocol with two implementations, the Wayland one and an offscreen one
  (a `CGBitmapContext` per window plus an event-injection seam), so most of
  AppKit's tests run in-process with no WindowServer. Only `WaylandClient`
  and end-to-end tests need the WindowServer (the integration package).
- **Done 2026-11-28** (Linux, offscreen). `FrameArt`, `FrameMetrics`,
  `ArtBitmap` and the `Art` canvas helpers moved from the WindowServer into
  `Appearance` (SPI), and `FrameArt.Key` gained per-light `disabled` state;
  the WindowServer's 96 tests and Appearance's 39 pass after the move.
  `NSWindow` draws the `window` part (pinstripe under a rounded top), then
  `FrameArt.drawTitleBar` straight into its context, the content views, and
  the grip when resizable; a test checks the title bar equals FrameArt's
  bitmap to one level wherever the art is opaque. Style mask: close needs
  `.closable`, minimise `.miniaturizable`, zoom `.resizable`; disabled
  lights are grey and inert, and About This Mac's `[.titled, .closable]`
  gives grey minimise and zoom and no grow box. Lights track presses (a
  light acts only on release over it) and hover lights all three. The title
  bar starts a move and the grow box a resize, both through the backend.
  `NSView`: settable `frame` and `bounds` (bounds origin only), flipped
  coordinates in conversion, hit-testing and drawing, `isMousePoint(_:in:)` with
  Cocoa's edge rule, springs and struts sharing a change among flexible
  parts in proportion to their sizes (min-y is the margin at the smaller
  y, flipped or not), the key-view loop (explicit `nextKeyView`, or
  `recalculateKeyViewLoop()`'s top-to-bottom, left-to-right order when the
  app linked none), Return and Escape through `performKeyEquivalent` and
  `cancelOperation(_:)`, the first click on an inactive window stopping
  unless the view accepts first mouse. `WindowBackend` /
  `WindowBackendProvider` (SPI) is the seam; `OffscreenBackendProvider`
  implements it. 33 tests in 0.17 s.
  **Not done here:** the default-button cell (P3.5 owns buttons; Return
  reaches any view whose key equivalent is Return); the document-edited dot
  (the lights have no dot state yet); hover over an inactive window's
  lights (FrameArt draws an inactive window's lights grey whatever the
  pointer does); bounds scaling; tracking areas; focus rings (P3.5); the
  Wayland backend (P3.1's WaylandClient).
- **Wayland backend done 2026-11-28** (Linux). `WaylandBackendProvider` /
  `WaylandWindowBackend` (SPI) put each `NSWindow` on a WaylandClient
  toplevel, created on `orderFront` and destroyed on `orderOut` (Wayland has
  no hide). `present` draws the whole window, Aqua frame included, into a
  bitmap at the window's scale and asks for a frame; WaylandClient's render
  callback copies it into the shm buffer. A size change goes to the
  compositor as a request; configures come back through
  `_backendConfigured` (size, zoomed = maximized) and `_backendActivated`;
  minimise is `xdg_toplevel.set_minimized` (only the compositor restores:
  the next activation deminiaturizes); the close request is `performClose`.
  The title bar and grow box hand the drag to the compositor
  (`xdg_toplevel.move`/`resize` with the press's serial). Pointer events
  become `NSEvent`s in base coordinates with Cocoa's click counting (500 ms,
  4 points); scroll values are negated to Cocoa's sign. Keys carry Cocoa's
  characters (Return `\r`, Backspace `\u{7f}`, back-tab `\u{19}`, arrows
  and function keys in the private-use range Cocoa documents) and the Mac
  virtual key code of the key's position (an evdev table; keys without one
  report 0xFFFF); Command is the logo key (Mod4), as in ADE; modifier
  changes send `flagsChanged`. `NSApp` picks Wayland when a compositor
  answers and offscreen otherwise, on first use; `OTO_APPKIT_BACKEND` forces
  either (a forced Wayland with no compositor exits).
  **The run loop:** not WaylandClient's `attachToMainRunLoop` (a main-queue
  source), which never fires once `dispatchMain()` has run (an async main,
  a test runner): the main actor's loop is then not the main queue's. As
  MenuWire does (P3.6), a read source fires on its own queue, suspends
  itself and hands a non-blocking `Display.pump` to the main actor's
  `RunLoop.current` with a zero-delay timer; key repeats get a timer on the
  same loop (`Display.nextRepeatMs`, new). Without the main-queue attach,
  WaylandClient flushes each request as it is made. The integration suite
  runs the app both ways (top-level `run()` and after `dispatchMain()`).
  **Menus:** `WaylandBackendProvider` is a `MenuSurfaceProvider`: a menu is
  an xdg_popup from its window (anchored at the rectangle MenuTracking
  gives, in top-left coordinates) or from its parent menu's row (a
  submenu); the tracker draws into the popup's buffer and gets the pointer;
  keys stay with the window during the grab (ADE §2.12) and reach the menu
  through `NSApp`. `setMenuAddress` passes the window's MenuWire address to
  `otorongo-menu-v1` and keeps it across `orderOut`.
  **Deviations:** screens are 1024 × 768 until a configure carries bounds
  (a client learns no output geometry it could use); no beep.
- **Integration tests (`otorongo-integration`, tests only).** A headless
  WindowServer and an AppKit app (`IntegrationApp`), each a process with a
  private runtime directory and `HOME` (so remembered window places never
  touch the person's own), virtual input through `oto-vpointer` and
  `oto-vkeyboard`, and the WindowServer's `--capture` written as it ends.
  Eight tests, each 0.2–0.6 s (the whole suite about 3.4 s): the window
  shows AppKit's frame (close light, pinstripes, white content) and the
  server's shadow below and none above; a title-bar drag moves it 100
  points; a grow-box drag resizes it to 360 × 263; the close light closes
  it; typed keys reach the first responder; a menu opens as a popup where
  MenuTracking anchored it and a click chooses its second row; Down, Down,
  Return choose the same row; and the app run from an async main (after
  `dispatchMain()`) is served too. The tests find the binaries in the
  sibling packages' builds and skip, saying why, when they are missing;
  `tools/dev` builds the WindowServer before them.
  **Found:**
  - ~~The WindowServer gives a newly mapped window no keyboard focus~~:
    **wrong, checked afterwards.** It does focus a new window on map
    (`Compositor.mapped`), and a keyboard that arrives later is told about
    the focused window too. The typing test now types without clicking
    first and passes, and `aNewWindowHasTheKeyboardAtOnceExceptUnderTheLock`
    pins it in the WindowServer's tests.
  - Processes the test runner starts can ignore SIGTERM (Foundation's
    `Process` leaves the signal mask the runner had), so the tests end
    their children with SIGKILL.
  - An open menu had no shadow under it. **Fixed:** the WindowServer now
    draws `ShadowArt`'s menu shadow under every `xdg_popup` (P2.10);
    `anOpenMenuHasTheMenuShadow` checks the capture.
  - Earlier `WaylandClientTests` runs left headless WindowServers running
    after their test process ended (21 found, all from one worktree's
    runs); the integration tests leave none.

### P3.5 Controls and cells

`NSControl`/`NSCell` with target, action, `objectValue`, `stringValue`,
`doubleValue`, `isEnabled`, `controlSize` (regular; small and mini are
unverified parts), drawing through Appearance parts:

- `NSButton` (push, checkbox, radio; `NSButtonCell` types and states;
  default button pulsing at Jaguar's rate);
- `NSTextField` (editable, selectable, labels; a field editor on
  `OtoTextModel` with caret blink, selection, Return and Tab handling;
  `NSSecureTextField` if cheap);
- `NSSlider` (horizontal and vertical, ticks), `NSPopUpButton` (menu from
  `NSMenu`, tracking from P3.6), `NSBox` (title, separator line);
- `NSFont` (system, bold, label sizes on OtoText's chain), `NSColor`
  (catalogue colours from the theme), `NSImage` (from PNG, offscreen),
  `NSBezierPath`, `NSAffineTransform`.

Each control's states render as goldens that equal the Phase 1 parts
(the parts are verified; the goldens prove AppKit lays them out the same).
The default button's pulse rate and the focus ring's look have no gallery
reference: they take the REFERENCE-SCREENS §5 route with their own records.

- **Done 2026-11-28** (Linux, offscreen). `NSCell`, `NSActionCell`,
  `NSControl` (flipped, as in Cocoa; values forwarded to the cell with
  Cocoa's conversions: `doubleValue` reads a string's leading number,
  whole numbers print without a fraction), `NSButton`/`NSButtonCell` (push,
  checkbox, radio, toggles; key equivalents with their modifier mask;
  Return = default button, Escape = cancel button; a drag off the button
  before release cancels), `NSTextField`/`NSTextFieldCell` (labels and
  editable fields), `NSSecureTextField`, `NSSlider`/`NSSliderCell`
  (horizontal and vertical, ticks, tick-only values, continuous), `NSBox`
  (separator, titled), `NSFont` (system 13, small 11, label 10 on the
  theme's interface and fixed-pitch chains), catalogue `NSColor`s, focus
  rings. The enums are C (`CAppKit.h`: button type, bezel style, control
  size, text alignment, tick position, box type, title position, border
  type) and `NSControl.StateValue` and `NSTextMovement` are typed integers
  as the modern SDK imports them.
  **Drawing equals the parts**: tests render each control's states and
  compare them with the Phase 1 part drawn directly (`button` normal,
  pressed, disabled; `button.default`; `checkbox` off/on/mixed; `radio`
  off/on; `textfield`; `slider` with ticks; `rule.separator`), at most one
  level apart. A push button's frame taller than 23 px (Cocoa's 32-pt
  layout frame) centres the bezel and insets it 6 pt each side.
  **Field editor**: AppKit's own, on `OtoTextModel` (Jaguar's is a shared
  NSTextView, Phase 5): typing, deletion, arrows by character, word (⌥)
  and line end (⌘), ⇧ to extend, ⌘A, click to place the caret, double
  and triple click; Return ends editing and sends the field's action, or
  presses the default button when the field has none; Tab and Shift-Tab
  move along the key-view loop; `controlTextDidBeginEditing` on the first
  change, `…DidChange`, `…DidEndEditing` with `NSTextMovement`. The caret
  blinks on `Timer(fire:interval:repeats:block:)` (the other initialiser
  fires at once here). The focus ring is the superview's to draw, after
  its subviews, 3 px outside the field.
  **Records** (REFERENCE-SCREENS §5): `default-button-pulse.md` (the
  default button is drawn still: no source gives the pulse), `caret-blink.md`
  (0.53 s), `slider-vertical.md` (the part turned a quarter). Appearance's
  `FrameArt` now colours an inactive window's lights when the pointer is
  over them (`gadget-lights-hover.md`'s rule). The Mac action probe's code
  runs unchanged on Otorongo (`ActionProbeTests`: PROBE OK, as on the
  owner's Mac); for that, `responds(to:)` moved from `NSResponder` to an
  `NSObject` extension, as every Cocoa object answers it (it can't be
  overridden natively).
  **Not done here / deviations:** `NSPopUpButton` (P3.6, menus); Cut,
  Copy and Paste work within the process only (the pasteboard server is
  Phase 4); Jaguar grouped radios with `NSMatrix`, which comes later, so
  radios sharing a superview and action are one group (10.8's rule); the
  default button does not pulse; small and mini control sizes draw the
  regular parts (unverified sizes); tick marks above the track are not
  offered. The package's 91 tests pass in 0.22 s (60 in AppKitTests, each
  under 0.25 s); Appearance's 40 and the WindowServer's 99 still pass.

### P3.6 Menus

- `NSMenu`, `NSMenuItem` (title, action, target, key equivalent and
  modifier mask, state, enabled, submenu, separator, tag, representedObject).
- `NSApplication.mainMenu` → MenuWire vocabulary: each item's action
  becomes a verb, validation calls `validateMenuItem:` through the
  responder chain on `validate`, `activate` performs the action through
  the chain. Changes push `changed` (coalesced, §2.90).
- Key equivalents resolve through `performKeyEquivalent:` on the key
  window, then the main menu.
- Pop-up and context menus as `xdg_popup`s, with ADE's tracking behaviour
  (rows, stepping over separators and disabled items, submenus, Escape).
- **Done 2026-11-28** (Linux; offscreen, plus a live `otorongo-menu-v1`
  test). In `AppKit`: `NSMenu.swift`, `MenuTracking.swift`,
  `MenuExport.swift`, `PopUpMenu.swift`, `StateValue.swift`; in
  `WaylandClient`: `otorongo-menu-v1`'s client side.
  - **Classes:** `NSMenu` (items, insert and remove, look-ups by title,
    tag and index, `autoenablesItems`, `update()`, `performKeyEquivalent`,
    `popUpContextMenu(_:with:for:)`), `NSMenuItem` (title, action, target,
    key equivalent and modifier mask, state, enabled, hidden, tag,
    represented object, submenu, `separator()`), `NSMenuItemValidation`,
    `NSApplication.mainMenu`, Cocoa's function-key characters, and
    `NSControlStateValue` (`.on`/`.off`/`.mixed`, with Jaguar's
    `NSOnState`…) for menu items and, later, `NSControl.StateValue`.
  - **Validation as Cocoa does it:** no action → disabled (unless it opens
    a submenu); the target, explicit or found along the nil-target chain,
    must have the action; then its `validateMenuItem(_:)` decides. Natively
    the validator must conform to `NSMenuItemValidation` (a formal protocol
    since 10.14; there is no runtime to ask).
  - **Key equivalents:** the key window first, then the main menu
    (`NSApplication.sendEvent`); ADE's rules: Caps Lock ignored, an
    uppercase equivalent or Shift with a letter means ⇧, the other
    modifiers must match exactly; a disabled item's equivalent does nothing.
  - **MenuWire export:** setting `mainMenu` checks in
    `menus.<bundle id>.<pid>` (with `bootstrapd`, or the runtime-directory
    socket); verbs are selector names (`paste:`, then `paste:#2` for a second
    item with the same action), keys converted, `validate` runs the item's
    validation, `activate` sends its action through `sendAction`, and edits
    are pushed as one `changed` per run-loop turn. Every window's backend is
    given the address (`WindowBackend.setMenuAddress`, default no-op), and
    `WaylandClient.Window.setMenuAddress(_:)` sends it with
    `otorongo-menu-v1` when the WindowServer offers it.
  - **Tracking** (`MenuTracker`, ADE's AquaMenu behaviour): rows, stepping
    over separators and disabled rows, submenus on hover or → / Return,
    ← back, Escape ends the chain, keys to the deepest menu entered,
    choose on release; while a menu is open the app's keys go to it.
    Drawn with the verified `menu*` parts and **measured text placement**
    (new rows in `refcheck/metrics-chrome.md`, from `full`: 14 pt, ink from
    22 px in; key equivalents ending 13 px from the right edge). Checked by
    eye at 4×. Unverified (§5 route): a disabled item's grey and the gap
    between title and key column.
  - **The seam:** `MenuSurfaceProvider.openMenu(_:size:anchor:)` returning a
    `MenuSurface`; the offscreen provider conforms (bitmaps tests drive).
    The Wayland backend conforms by opening an `xdg_popup` and passing its
    pointer and keys to the tracker. Without a provider, menus don't open
    and key equivalents still work.
  - **Pop-up buttons:** `PopUpMenuModel` holds the pop-up list and
    pull-down rules (selected item checked and opened over the button;
    pull-down shows its first item as the title and hides it in the menu)
    and tracks the menu. `NSPopUpButton`/`NSPopUpButtonCell` subclass
    `NSButton`/`NSButtonCell` (P3.5), so they are thin wrappers forwarding
    to this model, written with those classes. **Done afterwards**
    (`NSPopUpButton.swift`): items (`addItem(withTitle:)`,
    `addItems(withTitles:)`, `insertItem`, `removeItem`, `removeAllItems`,
    `itemTitles`, `item(at:)`, `indexOfItem(withTitle:/withTag:)`),
    selection (`selectItem(at:/withTitle:/withTag:)`, `selectedItem`,
    `indexOfSelectedItem`, `titleOfSelectedItem`), `pullsDown`, a settable
    `menu` (its items copied), drawn with the verified `popup` part (equal
    to it within one level; `popup.small` for small sizes, unverified). A
    press opens the menu through the menu surface provider; a choice
    selects the item (a pop-up list) and sends the button's action.
    `PopUpButtonTests` (offscreen) and `aPopUpButtonChoosesByClick`
    (integration, a real `xdg_popup`) check it.
  - **Run-loop finding:** a main-queue `DispatchSource` never fires while
    main-actor code is busy turning `RunLoop.current` (any test, and an app
    after `dispatchMain()`). The MenuWire service's source fires on its own
    queue, suspends itself, and schedules the serving as a zero-delay timer
    on the main-actor thread's run loop, resuming afterwards. Window
    backends that use main-queue sources have the same problem.
  - Tests: 10 in `MenuTests.swift` plus a live `otorongo-menu-v1` test;
    the AppKit package's 68 tests run in 0.5 s, the slowest (the live
    test, which starts a WindowServer) 0.42 s.

## 8. Workstream C: services

### P3.7 `bootstrapd` and MenuWire

- `bootstrapd` per P3.0a, on `OtoIPC`; `loginwindow` starts it before the
  WindowServer and passes services their check-in sockets. The client side
  (check-in, look-up, and the runtime-directory fallback) is a library in
  `OtoIPC`, so AppKit and services use the same code.
- MenuWire from ADE (describe, validate, activate, subscribe, 2 s client
  timeouts, a stalled subscriber never blocks the service), names checked
  in with `bootstrapd`; `otomenu` CLI.
- `otorongo-menu-v1.xml` (MIT): `set_address(surface, address)`; the
  WindowServer remembers it per surface and reports it in
  `otorongo-shell-v1.focused` (which carries an empty address today).
- **Done 2026-11-28** (Linux; FreeBSD with the merge).
  - **`bootstrapd`** (`otorongo-services`: `BootstrapCore` and the
    executable) and its client in `OtoIPC` (`Bootstrap.swift`), as
    SERVICES §2 now describes. One poll loop; every connection
    non-blocking, so no client or service can stall it; the only state is
    the table of names. A look-up hands the service a fresh socket pair end
    with the client's uid, gid and pid read from the client's own
    connection. Names are checked as bytes: 1–64 of [A-Za-z0-9._-]; a name
    ending in `.<decimal>` is per-process and only that pid may claim it;
    any other is a system name, claimable only through a connection
    `loginwindow` granted for exactly that name.
  - **Granting system names.** `loginwindow` starts `bootstrapd` first, with
    its end of a control socket pair as descriptor 3. For a component with
    a service name it makes a socket pair, sends one end to `bootstrapd`
    over the control connection (`grant {name, connection}`), and hands the
    other to the child as descriptor 3 with `OTO_BOOTSTRAP_FD=3`; the
    child's `Bootstrap.checkIn` uses it, then unsets the variable and makes
    the descriptor close-on-exec. No pid races, no tokens: holding the
    connection is the right. `bootstrapd` exits when the control connection
    closes; `loginwindow` ends the session if `bootstrapd` exits, and stops
    it last. **Deferred:** a child is handed one descriptor, so a component
    can't yet be both a privileged shell process and a service (refused
    with a message); Phase 4's SystemUIServer needs both.
  - **Without `bootstrapd`** (`--no-bootstrapd`, or none on `$PATH`):
    services listen on `<runtime dir>/<name>.sock`, clients connect there,
    credentials come from the socket.
  - **MenuWire** in `OtoIPC` (`MenuWire`, `MenuService`, `MenuClient`) from
    ADE, with names through `bootstrapd`, no D-Bus `target`, key names and
    slugs read as bytes, typed throws, and the stalled-subscriber fix:
    subscriber connections are non-blocking and a full one is skipped (a
    `changed` is already waiting in it). `otomenu` in `otorongo-services`.
    Service names are `menus.<bundle id or name>.<pid>`; `otomenu` resolves
    `converter` to `menus.com.example.converter.<pid>` by the bundle id's
    last part.
  - **`otorongo-menu-v1`**: `set_address` only (the menu bar's half lives in
    `otorongo-shell-v1`); errors `foreign_surface` and `bad_address`; C in
    `menu.c`, one record per surface, forgotten with the surface. The
    shell's `focused` now carries the front application's address: its
    focused window's, else any of its windows', and is re-sent when it
    changes.
  - Tests: 14 MenuWire and fallback tests in `OtoIPC` (0.3 s), 6
    `bootstrapd` tests against the real executable with `otomenu` as a
    second process (0.02 s: the service sees the client's pid, not
    `bootstrapd`'s), 4 new `loginwindow` tests (start order, a grant reaching
    its service, both-kinds refused, `bootstrapd` exiting ends the session),
    3 new WindowServer tests (the address followed through focus and
    activation, any window of the application, a bad address disconnects).

### P3.8 `otorongo-bundle` (in `otorongo-devtools`)

- Assemble `Foo.app/Contents/{MacOS,Resources,Info.plist}` from a SwiftPM
  product and a resources folder (ADR-0006), and `open`-style launching for
  tests (`loginwindow` login item or direct exec). `lsd` indexing is
  Phase 4.
- **Done 2026-11-28** (Linux). `BundleCore.Bundler` and the
  `otorongo-bundle` CLI (`--executable --name --identifier [--version]
  [--principal-class] [--resources] [--info-plist] [--output]`) make
  `Contents/MacOS/<name>` (mode 755), `Contents/Resources` (the folder,
  copied), `PkgInfo` (`APPL????`) and an XML `Info.plist`: a template's
  keys first, the bundle's defaults where it has none
  (`CFBundlePackageType`, versions, `NSPrincipalClass`, `OTOArchitectures`),
  and `CFBundleName`, `CFBundleExecutable` and `CFBundleIdentifier` always
  the bundle's own. Foundation's `Bundle` reads the result. Three tests in
  milliseconds. Launching from a bundle is direct exec until `lsd`.

## 9. Workstream D: the sample and the checks

### P3.9 The sample app

- **Currency Converter-style**, written for Otorongo (not Apple's tutorial
  code): a window with three text fields with labels, a Convert push
  button (default button), a separator box; `AppDelegate` and a controller
  with `@IBAction func convert(_ sender: Any?)`; a main menu with the
  application menu (About, Hide, Quit), Edit (Cut, Copy, Paste, Select
  All) and Window (Minimize).
- Built only against `import AppKit`'s public API, with no `@_spi`.
- The two-SDK checklist (`samples/TWO-SDK.md`): build on a Mac with the
  documented shim, the steps to run, and what must match.
- **Done 2026-11-28 (Otorongo half; the Mac half waits for the owner).**
  `Packages/otorongo-samples` holds `CurrencyConverter`: `main.swift`,
  `AppDelegate.swift` (the window and menus in code, no nib) and
  `Converter.swift`, all `import AppKit` only. The window is titled,
  closable and miniaturizable but **not resizable** (the form has one
  sensible size), so its zoom light is grey. The result is also written to
  standard output (`converted 230.00`), which is how the integration tests
  read it; on a Mac it goes to the console.
  - **The Mac build:** the manifest is the only place that differs. On
    macOS it depends on `samples/otorongo-actions` (the no-op `@Responder`
    macro, moved there from `action-probe`, which now uses it too);
    elsewhere on Otorongo's AppKit. Sources with actions say
    `#if canImport(OtorongoActions) import OtorongoActions #endif`.
    `samples/make-mac-app.sh` wraps the Mac build in `CurrencyConverter.app`,
    because macOS gives an unbundled executable no menu bar.
  - **The API list** in `samples/TWO-SDK.md` names each class and method
    with its Jaguar Objective-C spelling; the owner confirms availability
    in Xcode's Quick Help on the Mac run. One later spelling is flagged:
    `NSApplicationDelegate` is a formal protocol only since 10.6 (an
    informal one in Jaguar).
  - **AppKit additions** the sample needed: `NSApplication.hide(_:)`,
    `unhide(_:)`, `isHidden` (windows ordered out and back, since a
    Wayland client can't hide an app; the Dock's unhide is Phase 4),
    `orderFrontStandardAboutPanel(_:)` (name, version and copyright from
    Info.plist; unverified, REFERENCE-SCREENS §5), and `NSTextField`'s
    `validateMenuItem(_:)` (Cut and Copy need a selection, never in a
    secure field; Paste needs clipboard text; Select All needs text).
    `SampleSupportTests` cover them.
  - **Tests:** `CurrencyConverterTests` (the arithmetic and the menus, no
    window) and `otorongo-integration`'s `SampleTests`, each 0.46–0.56 s:
    typing and Return convert (exit criterion 2); ⌘A ⌘C, Tab, ⌘V, Return
    in the fields; and exit criterion 6: `oto-shellwatch` (a new
    WindowServer test client, a stand-in for the menu bar) binds
    `otorongo_shell_v1` on a privileged connection the test makes and hands
    it as standard input, and reads the app's MenuWire address from
    `focused`; the test then describes the menus, sees Copy and Select All
    disabled in an empty field, Select All enabled after typing, Copy
    enabled after activating Select All over MenuWire, and ends the app
    with Quit. The session's MenuWire runs on the runtime-directory
    fallback (no `bootstrapd` in the test session).
  - **Seen:** a capture of the sample after `0.92` × `250`: the Aqua frame
    with a grey zoom light, the pinstriped content, the three fields with
    `230.00`, the separator and the blue default Convert button, and the
    rate field selected again with its focus ring.

- **Fixed 2026-11-28: keys lost in the FreeBSD jail.** `typingAndReturnConvert`
  and `commandKeysCutCopyAndPasteInTheFields` failed every time in the jail
  (the app printed nothing) and once on a loaded Linux host. Cause, from the
  app's `WAYLAND_DEBUG` trace: the WindowServer offered the seat's keyboard
  capability only when the first keyboard appeared. `oto-vkeyboard` is that
  keyboard, and it sends its keys right after its own round trip; the app
  had not yet answered the new capability with `get_keyboard`, so the keys
  went to a client with no `wl_keyboard` and were dropped. Its keymap and
  `enter` then arrived after them (serial 24 after the keys' 8–23). The
  slower debug build in the jail lost the race every time. The fix is in the
  WindowServer: the seat offers keyboard and pointer from start-up, as a
  Jaguar machine always has both, so clients bind them as they connect and a
  keyboard plugged in later is entered before its first key (new test
  `aKeyboardPluggedInLateGetsItsFirstKeysThrough`, which fails without the
  fix). The tests also stopped sleeping: they wait for the WindowServer's
  `focused` event for the app (`Session.waitForAppWindow`, through the
  stand-in menu bar) before clicking, and for `oto-vkeyboard`'s `ready`
  instead of 50 ms. Ten consecutive integration runs pass on both hosts;
  the slowest test is 0.71 s in the jail.

### P3.10 Live reference checks of AppKit windows

- `aboutgui` rebuilt from a real `NSPanel`, views and an `NSButton` in a
  test app, run under the headless WindowServer, captured and checked with
  P2.12's live mode, frame, button and shadow unmasked, with no window-state
  acceptances.
- Every §2 control drawn by AppKit in a live window and checked against
  its Phase 1 reference crop.
- Control goldens (P3.5) frozen only once these pass.
- **Done 2026-11-28** (Linux; exit criterion 4). All thirteen checks pass
  (refcheck/scenes.md, "Live AppKit windows"):
  - **The path.** `oto-livescene --app PATH --scene NAME` starts an AppKit
    app against its in-process headless WindowServer, places the app's
    windows at the reference's frames through remembered places (its app id
    is the executable's name), makes one active, waits until the app stops
    committing, and captures. A recipe's `live.app` names the
    `otorongo-integration` product and scene; a new `crop` key judges one
    control's rectangle. `RefCheckApp` builds each reference's window from
    real AppKit classes, rectangles in the references' own pixels.
  - **`aboutgui-appkit`**: an `NSPanel` (titled, closable), labels and a
    "More Info…" `NSButton` in Cocoa's 32-pt frame. **PASS with 7
    accepted**, all in the close light and the button's left cap, citing
    `gadget.close-active` and `button-regular@shutdownwindow-1`. The grey
    lights and missing grow box come from the style mask: **no
    `live-window-state` acceptance**, which `aboutgui-live` needed.
  - **Twelve controls**, each in a live AppKit window at its reference's
    frame and judged in its Phase 1 crop: push button (power-1, openfile
    Cancel), disabled push button (openfile Open), checkbox on (power-1,
    display-1) and off (display-1), radio off and on (appearance-1),
    separator `NSBox` (appearance-1), ticked slider (power-1), text field
    (font-1), focused text field with selected text and its halo
    (keyboard-1). Six pass with no difference; the rest with accepted
    regions citing the part records that document them.
  - **AppKit draws every one pixel-identically to Phase 1's part render**
    of the same crop (within 1 level), so what the acceptances cover is
    the parts' own recorded deviations, which these crops' scan lines cross
    for the first time (cap rims, radio rims, the check glyph). One new
    record, `checkbox-on@display-1`: the check glyph's anti-aliasing on row
    9, placement exact (best offset 0,0 by RMSE), as `checkbox-on@power-1`
    records for another row.
  - **Fixed:** `NSSlider` with more than 12 ticks drew only 12 (the part's
    count mode stops there); it now passes the even spacing instead
    (power-1: 16 ticks, 22 px apart, now an exact match). `oto-livescene`
    gives the display a margin below the canvas (the WindowServer fits a
    window so its shadow stays on screen, and font-1 cuts the shadow off),
    and a failure no longer leaves the app running.
  - **Not judged here:** the Open panel's own halo (`focusring.outside`,
    `NSOpenPanel`'s in Phase 5; an ordinary field's halo is, on
    keyboard-1); the default button (its only reference, shutdownwindow-1,
    is a borderless alert AppKit doesn't draw yet; `ControlTests` prove it
    equals the `button.default` part); `NSPopUpButton` (not in main when
    this ran). Tab panes and the Open panel's dialog pinstripe are drawn by
    stand-in views of those Appearance parts, as Phase 1's recipes did.
  - **Goldens:** eleven AppKit control goldens frozen after the checks
    passed (`Tests/AppKitTests/Goldens/appkit`, `OTO_GOLDEN_UPDATE=appkit`).
  - **Tests:** `LiveAppTests` (integration, 0.47 s) runs the path and checks
    the panel's window state without the references; a devtools test parses
    `live.app` and `crop`.

- **NSPopUpButton added after the merge (2026-11-28):** `appkit-popup@appearance-1`
  (the "Blue" pop-up, label masked, the Phase 1 record's scan lines) passes
  with no accepted differences; the render equals the reference crop.

## 10. Dependency order and rough size

```
P3.0 (owner) ─► P3.2 ─► P3.3 ─► P3.4 ─► P3.5 ─► P3.9 ─► P3.10 ─► exit
                 P3.1 ──┘         └─► P3.6 ─┘
                 P3.7 (bootstrapd, MenuWire, menu-v1) ─► P3.6
                 P3.8 ─► P3.9
```

| Workstream | Size | Notes |
|---|---|---|
| A: WaylandClient | medium | Adapt `surface`, add decoration, scale and cursor protocols |
| B: AppKit core | **large** | New code: ADE has no structure to import |
| C: services | medium | `bootstrapd` is new; MenuWire is an import |
| D: sample and checks | medium | The verification loop as in Phases 1–2 |

## 11. Risks

| Risk | Mitigation |
|---|---|
| AppKit grows without bound | The sample's needs are the boundary for Phase 3 (§2 Out) |
| `@MainActor` and run-loop integration fight Foundation on FreeBSD | Spike A's `DispatchSource`-on-main pattern; a test that the run loop serves Wayland, a socket and a timer together |
| The two-SDK test can't be run (no Mac) | P3.0b; the Otorongo half still gates, and the source stays Mac-shaped by API review |
| Frame art drifts between AppKit and the WindowServer | One implementation in `Appearance` used by both (P3.4) |
| Client-side frames look different from server-side ones | Both pass the same live reference check |

## 12. Exit checklist (2026-11-28)

Final runs on `e201111`: every package's tests, `tools/check-library-evolution.sh`
and `tools/dev bench` pass on Linux (Fedora 44, Swift 6.3.1) and in the
`otorongo-ci` jail (FreeBSD 15.1 amd64, Swift 6.4.0). Every test is under a
second (slowest: 0.71 s, an integration test in the jail).

**Review pass (2026-11-28, after `965c7ac`), Linux only; the jail run is
the lead's.** Rows 2, 4, 5 and 7 claimed more than had been run; what was
run since is in each row. Every package's tests pass on Linux after it
(slowest single test 0.62 s, `hoveringAnyLightShowsAllThreeSymbols`, which
takes two sessions because a capture ends its session), and `tools/dev
bench` passes with `WLR_RENDERER=gles2` too (C1 0 of 600 missed in both
modes, C2 0 of 600, allocations 0 in both gates).

| # | Criterion (§1.1) | Result |
|---|---|---|
| 1 | New packages build and test on both hosts; every test under a second | **Done.** `otorongo-appkit` (110 tests on Linux), `otorongo-services` (7), `otorongo-samples` (2), `otorongo-integration` (19: real apps under a headless WindowServer process with virtual input), plus additions to `otorongo-ipc`, `otorongo-shell`, `otorongo-windowserver` and `otorongo-devtools`. |
| 2 | The sample runs headless on both hosts and nested on Linux; converts, menus and key equivalents work | **Done** headless on both hosts: typing a rate and an amount and pressing Return prints `converted 15.00`; ⌘A/⌘C/⌘V move text between fields. **Nested on Linux, run in the review pass:** `WindowServer run` nested in the Linux Wayland session (GLES2), CurrencyConverter on it with no `bootstrapd`; typing through `oto-vkeyboard` printed `converted 15.00`, `otomenu` described its menus through the runtime-directory fallback and quit it with `terminate:`. **Also under headless sway** (a compositor without `otorongo-menu-v1` or `bootstrapd`): the same typing converted, `otomenu` found the app through the fallback, and a `grim` capture showed AppKit's Aqua frame and controls. That run found that a non-resizable window didn't say so: sway stretched the fixed form over the whole output. AppKit now sets min = max for a window without `.resizable`, and sway floats it at its own size (seen in a second capture; no automated test, since our WindowServer doesn't act on size limits). |
| 3 | Two-SDK test: the same source builds and behaves the same on a Mac | **Otorongo half done; Mac half waits for the owner.** The action-path probe passed on the owner's Mac (P3.0b) and runs unchanged on Otorongo (`ActionProbeTests`, PROBE OK). The sample's Mac run follows `samples/TWO-SDK.md` (a bare Swift 6 build first: the probe built in Swift 5 mode). **The sample's API table in `TWO-SDK.md` is unverified:** it was written from knowledge of Apple's documentation, not checked against it (no documentation fetch was available); the owner confirms each entry in Xcode's Quick Help during the Mac run, which the clean-room rule requires before the row closes. **Owner's Mac run, 2026-11-29 (build log and one screenshot):** `swift build` completed with no errors. Warnings: 9 expected ones about `#selector`, and 31 about main-actor isolation, all in `makeWindow()` and `makeLabel()` in `AppDelegate.swift`, which our toolchain didn't report. `AppDelegate` is now marked `@MainActor`; the Linux sample and integration tests pass with it, and **the Mac rebuild is not yet run**. The screenshot shows the sample running with its three labelled fields, separator, default button and disabled zoom button; 15 × 30 shows `450.00`, with the rate selected again. **Still unreported:** the console line, TWO-SDK steps 3–7 and the API table's Quick Help check. The row stays open. |
| 4 | Live reference checks of real AppKit windows | **Done.** `aboutgui-appkit` (a real `NSPanel` whose style mask gives the grey lights and no grow box; no window-state acceptances) and 13 control checks (`appkit-*`, push buttons normal and disabled, checkboxes, radios, separator, slider, text fields plain and focused, pop-up) pass, every acceptance citing an existing part record; AppKit's controls draw within one level of the verified Phase 1 parts. 11 AppKit control goldens frozen after the checks passed (group `appkit`). **Review pass:** the checked checkbox's records (`checkbox-on@power-1`, `checkbox-on@display-1`) were FAIL with "deliberate" deviations, and `appkit-checkbox-on@display-1` accepted a difference citing one of them. Both references show the same hand-tuned check-mark glyph, so the part was fixed rather than accepted: the mark is now a polygon fitted to both, the inner side band and the side shadow were refitted, both part records and all three live checkbox checks pass with **no** accepted difference, and only the checkbox goldens were refrozen. The default button still has no live check: its only reference is a borderless alert AppKit can't draw yet (its pixels equal the verified `button.default` part offscreen). |
| 5 | Client-side frame behaves as the WindowServer's | **Done.** AppKit draws the frame (shared `FrameArt` in Appearance); the WindowServer honours `client_side` and draws only the shadow. Under the WindowServer, integration tests cover move, grow-box resize and close, and (added in the review pass) minimise (the window is hidden), zoom (it fills the usable area below the menu-bar strip), hovering one light (all three show their symbols) and a pressed light (darker; released off it, nothing happens). That pass found that a pointer entering a window straight over the lights showed no hover, since NSWindow updated the lights on `mouseMoved` only; it now does on `mouseEntered` too. |
| 6 | MenuWire through `otorongo-menu-v1` with a stand-in bar | **Done.** A privileged stand-in client hears the app's address in `otorongo-shell-v1.focused`, then describes (CurrencyConverter, Edit, Window), validates (Copy and Select All disabled in an empty field, enabled after typing and Select All), activates, and quits the app over MenuWire. |
| 7 | `bootstrapd`: check-in, look-up, name spaces, client credentials; AppKit works without it | **Done.** System names only through `loginwindow`'s grant; per-process names only for their own pid; the service sees the client's pid, not `bootstrapd`'s; the runtime-directory fallback serves tests and nested runs. **Real session (review pass, `tools/smoke/session.sh`, a few seconds so a smoke run rather than a test):** `loginwindow --autologin --headless` starts the real `bootstrapd`, then the real WindowServer, then CurrencyConverter as a login item; typing converts; `otomenu` finds the app through a `bootstrapd` look-up (no fallback socket exists) and quits it over MenuWire; log-out ends the session. It found `bootstrapd` left `bootstrap.sock` behind (it exited before its daemon was released); fixed, with two tests. Without `bootstrapd` and without `otorongo-menu-v1`: the nested and sway runs of row 2. |

**Known gaps:** `tools/check-library-evolution.sh` checks CoreGraphics only,
and AppKit's emitted module interface is not verified
(`-no-verify-emitted-module-interface`: the verifier cannot see AppKit's C
module from SwiftPM), so AppKit's ABI stability across updates is untested.

**Found 2026-11-29, planning Phase 4:** `NSImage` and `NSBezierPath`,
listed in §2 and §7, are not in `otorongo-appkit`. No exit criterion named
them, and this checklist didn't record the gap. They move to
[PHASE4](PHASE4.md) S1. `NSAffineTransform` comes from Foundation (checked on
Linux), without AppKit's drawing additions.

### What Phase 3 learned that later phases need

- **Cocoa's `sendAction(_:to:from:)`** sends to an explicit target unchecked
  (an unknown selector raises); only a nil target walks the chain and
  returns false (the owner's Mac run, P3.0b).
- **Run loops on this Foundation:** after `dispatchMain()` (swift-testing,
  async mains) main-actor code runs where `RunLoop.main` can't be run, and
  main-queue `DispatchSource`s never fire while it turns `RunLoop.current`.
  AppKit runs `RunLoop.current`, sources fire on their own queue and hand
  work over with zero-delay timers; requests outside event handlers need a
  flush (a before-waiting observer). `Timer(timeInterval:repeats:block:)`
  fires at once; use `Timer(fire:interval:repeats:block:)`.
- **The WindowServer must offer the keyboard from start-up:** keys sent
  before a client binds its keyboard are lost (P3.9).
- **`SOCK_STREAM` is an enum on glibc and an integer on FreeBSD;** tests must
  give services a private runtime directory (the jail has none).
- **Unverified for want of a reference:** the default button's pulse (drawn
  still), the caret blink rate, the vertical slider, the disabled menu
  item's grey.
- **For Phase 4:** a child can be handed only one descriptor, so a process
  that is both privileged shell client and service (SystemUIServer) needs
  `Spawn.supervised` to pass several; the in-window menu strip and the real
  menu bar arrive together; the pasteboard is in-process only until `pbs`.
