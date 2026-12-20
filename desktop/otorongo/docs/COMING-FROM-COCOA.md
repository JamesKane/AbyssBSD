<!-- SPDX-License-Identifier: BSD-2-Clause -->

# Coming from Cocoa

For a developer who knows AppKit on the Mac. Otorongo's AppKit is Cocoa's public API as the modern Swift SDK
spells it, written clean-room for FreeBSD and Wayland. This page says what differs in the source you write, how to
build and run an app, what is not there, and how the same source builds on a Mac.

Every statement here was checked against the code at the time of writing (December 2026). Where it was not, it says
so. [API-COVERAGE](API-COVERAGE.md) lists what the public API declares; man pages are in [man/](man/).

## The short version

- **Same names, same spellings.** `NSWindow(contentRect:styleMask:backing:defer:)`, `NSButton`, `NSTableView`,
  `NSDocument`, `NSWorkspace`, `UndoManager`. Delegate methods and notifications are named as the modern SDK names them.
- **No Objective-C runtime.** Swift on FreeBSD has no `@objc` and no `#selector` ("Objective-C interoperability is
  disabled"). A selector is a *name*, and a class's actions are a *table* that the `@Responder` macro writes. Everything
  else follows from that.
- **No nibs.** Build windows and menus in code.
- **A bundle is `Foo.app/Contents/FreeBSD/Foo`**, not `Contents/MacOS/Foo`.
- **Preferences are plists** in `~/.config`, through the toolchain's own `UserDefaults`.
- **Not everything is built.** See [What is not there](#what-is-not-there).

Swift 6.4 from FreeBSD's `swift6` package is the toolchain; amd64 and aarch64 are the targets. Development also works
on Linux with Swift 6.3.1, which is what the examples below were run on.

## Actions, selectors and `@Responder`

On a Mac, `@IBAction` implies `@objc`, and the Objective-C runtime finds `convert:` by name. Here there is no runtime,
so three things stand in for it ([ADR-0003](adr/0003-framework-api-shape.md),
[spikes/selector-decision](spikes/selector-decision.md)):

1. `Selector` is a value type holding a name (`Hashable`, `Sendable`, `ExpressibleByStringLiteral`). AppKit re-exports it
   (`OtoRuntime`), so `import AppKit` is enough.
2. A class with actions carries **`@Responder`**. The macro reads the class's `@IBAction` methods and writes a table from
   selector to method.
3. `NSApplication`'s responder chain, a button's `target`/`action`, menu items and key equivalents look actions up in that
   table.

The controller of the Currency Converter sample (`Packages/otorongo-samples/Sources/CurrencyConverter/Converter.swift`):

```swift
import AppKit
#if canImport(OtorongoActions)
import OtorongoActions          // on a Mac only: see "The same source on a Mac"
#endif

@Responder
final class Converter: NSObject {
    var rateField: NSTextField!
    var dollarsField: NSTextField!
    var amountField: NSTextField!

    @IBAction func convert(_ sender: Any?) {
        let amount = dollarsField.doubleValue * rateField.doubleValue
        amountField.stringValue = "\(amount)"
    }
}
```

and where it is wired (`AppDelegate.swift`):

```swift
convert.target = converter
convert.action = Selector("convert:")      // never #selector
```

Rules that follow from the macro and the table (read from `Sources/AppKitMacros/Plugin.swift` and
`Sources/OtoRuntime/OtoRuntime.swift`):

- **Spell the selector as Swift spells it for Objective-C.** `func f(_ sender: Any?)` is `"f:"`; `func f(sender: Any?)` is
  `"fWithSender:"`. Then one `Selector("…")` is right on both platforms.
- **An action takes exactly one parameter, its sender.** The macro rejects any other count with a compile error. The type
  may be `Any?`, `Any`, or a class (`NSMenuItem`, `NSButton`); a sender of another type is cast, `as?` for an optional type
  and `as!` otherwise.
- **`@Responder` goes on every class that declares `@IBAction`s.** A subclass without it inherits its parent's table but its
  own new actions are not registered. A plain `NSObject` subclass works (the sample's controller is one); subclasses of
  `NSResponder`, `NSView`, `NSWindowController` and the rest already have a table to merge into.
- **Actions in an `extension` are not registered.** The macro reads only the class body. Declare them in the class.
- **Sending an action to a nil target** walks the responder chain (key view, views, window, window delegate, window
  controller, document, application, application delegate, and `NSDocumentController`) and returns `false` if nothing
  handles it. **An explicit target that lacks the action traps** with "unrecognized selector … sent to …", as Cocoa's does
  (checked on a Mac, macOS 27.2).
- **`responds(to:)` answers only for actions.** There is no `perform(_:with:)`, no `performSelector(afterDelay:)` and no
  `NSSelectorFromString`. Methods that are not `@IBAction`s cannot be reached by selector at all.
- **Menu validation is a formal protocol.** Conform to `NSMenuItemValidation` and implement
  `validateMenuItem(_:)`; there is no runtime to ask whether an object implements it. (Apple's SDK also has the formal
  protocol, since macOS 10.14, so this is the same source.)
- **Delegate methods have defaults.** `NSApplicationDelegate` and the other delegates declare every method and give each a
  default in a protocol extension, so you implement only what you need and never write `optional`.

Foundation's `NotificationCenter` and `Timer` have no selector forms here (the toolchain's Foundation has no `Selector`
type, so the methods cannot exist). Use `addObserver(forName:object:queue:using:)` and
`Timer.scheduledTimer(withTimeInterval:repeats:block:)`.

There is no key-value coding, key-value observing or bindings, and no `NSObjectController` family: AppKit's sources
declare none of them.

## The app skeleton

Nothing generates `NSApplicationMain`'s nib loading. The sample's `main.swift`:

```swift
import AppKit

let delegate = AppDelegate()
NSApplication.shared.delegate = delegate
NSApplication.shared.run()
```

`NSApplicationMain(_:_:)` exists, and calls `NSApplication.shared.run()`; it loads no nib. There is no
`@main`-on-the-delegate support yet. `NSApp` is a global, as on a Mac. The delegate builds what a nib would hold in
`applicationDidFinishLaunching(_:)`: `NSWindow`, the views, `NSApp.mainMenu`. Mark the delegate and helpers `@MainActor`;
AppKit's classes are main-actor isolated.

Menus: build an `NSMenu` tree and assign `NSApp.mainMenu`. The WindowServer's menu bar shows it (the tree is published to
the bar over MenuWire); where the compositor offers no menu bar the application draws an in-window strip and key
equivalents still work. Edit-menu items with no target (`Selector("copy:")`) travel up the responder chain to the field
being edited, as on a Mac.

### Nibs are absent

There is no `NSNib`, no nib loading and no `ibtool`. `@IBAction` works (a compiler attribute); outlets are ordinary
properties that you wire in code, as the sample does. FRAMEWORKS lists keyed `.nib` loading as a later phase; do not plan
on it. Autoresizing masks (springs and struts) are there; Auto Layout is not.

## Bundles

An application is a directory `Foo.app`:

```
Foo.app/Contents/
    Info.plist
    PkgInfo
    FreeBSD/Foo            the executable   (Linux/Foo on the development hosts; not MacOS/)
    Resources/             icons, SwiftPM resource bundles, anything you add
```

The platform directory name is the one difference from a Mac bundle, and it is deliberate: the toolchain's Foundation
finds `Bundle.main`'s identifier and resources only when the executable is in `Contents/<platform>`; from `Contents/MacOS`
both are nil (measured on both hosts, [ADR-0006](adr/0006-app-bundles-and-plists.md) amendment of 2026-11-30). `lsd`
launches `Contents/FreeBSD/<CFBundleExecutable>` (or `Linux`) and falls back to `Contents/MacOS/<name>`, which suits a
script. A Mach-O bundle's `Contents/MacOS` belongs to the personality, not to this.

`Info.plist` has the keys you know. The ones `lsd` reads are `CFBundleExecutable`, `CFBundleIdentifier`, `CFBundleName`,
`CFBundleDisplayName`, `CFBundleIconFile`, `LSUIElement` (no Dock tile), `CFBundleDocumentTypes`
(`CFBundleTypeExtensions`, `CFBundleTypeMIMETypes`) and `NSServices`. `otorongo-bundle` also writes
`CFBundlePackageType`, `NSPrincipalClass`, versions and `OTOArchitectures` (`amd64` or `aarch64`, an Otorongo key).

Your application's resources are `Bundle.main`'s, through the toolchain's unchanged `Bundle`. `.framework` bundles are
designed (SERVICES-IPC-BUNDLES §5) but no tool here makes or loads one, so let SwiftPM link what you use.

## Building and running

```sh
# 1. The SDK is a SwiftPM path dependency: a package of yours says
#       .package(path: "/path/to/Otorongo/Packages/otorongo-appkit")
#    and a target depends on  .product(name: "OtoAppKit", package: "otorongo-appkit").
swift build -c release --product CurrencyConverter

# 2. Make the bundle.
otorongo-bundle --build-dir .build/release --product CurrencyConverter \
                --identifier org.example.CurrencyConverter
#    -> ./CurrencyConverter.app (Contents/Linux/ on Linux, Contents/FreeBSD/ on FreeBSD)

# 3. Run it, inside a session.
open ./CurrencyConverter.app
```

`otorongo-bundle(1)` documents the flags (`--document-type` and `--icon-file` among them), and
[`open(1)`](man/open.1) the launcher. The sample package is `Packages/otorongo-samples`; it builds with
`swift build --package-path Packages/otorongo-samples --product CurrencyConverter`. The same package holds further
samples (`Tally`, `Scribble`) that were being written when this page was.

What was run for this page, on Linux (Swift 6.3.1): `swift build` of the samples package with a private scratch path,
`otorongo-bundle --build-dir … --product CurrencyConverter --identifier …`, which produced the layout above and an
`Info.plist` with the keys listed. **Not run for this page:** launching the sample under a session
(`open ./CurrencyConverter.app`). The system's own applications run that way (`tools/smoke/session.sh`,
`staged-session.sh`), and the sample is driven by the integration tests under a headless WindowServer, but a click-through
of the *bundled* sample was not done here. Running the bare executable with no compositor set did not print anything and
did not exit within five seconds, so start it in a session rather than from a bare terminal.

A bundle made this way carries a copy of the theme's resource bundle (the sample's debug bundle is about 25 MB) and
links the Swift runtime as shared libraries ([spike G](spikes/G-static-linking.md)). The install and ports story (`/usr/local/Applications`, the SDK package, a shared runtime) is
[PHASE7](PHASE7.md) S3; until it lands the SDK is the source tree. The `--link-resources-into` flag exists so that a set
of bundles shares one copy.

### Where applications live

`lsd` searches `~/Applications`, `/usr/local/Applications`, `/Applications` and `/System/Applications` unless
`OTO_APPLICATION_DIRS` says otherwise, and looks again whenever it is asked to launch, so an app you have just built into
`~/Applications` is found at once ([ADR-0008](adr/0008-install-layout.md); `otorongo-session(8)` sets its own default).
The Finder's "Applications" button goes to the first folder that exists of the system entries of `OTO_APPLICATION_DIRS`,
`/usr/local/Applications` and `/Applications` (`FinderCore/Places.swift`), and the top of the disk shows it as Applications.

## Preferences

`UserDefaults` is the toolchain's own and writes one property list per domain, named after the domain, in the XDG config
home: `~/.config/<domain>.plist` (spike A, tested on Linux and FreeBSD with `UserDefaults(suiteName:)`). It sees an
external edit after `synchronize()`. ADR-0006's intent that the Finder shows this folder as `~/Library/Preferences` is
**not built**: the Finder has no such view. The system's own domains are `org.otorongo.dock`, `org.otorongo.screensaver`
and `org.otorongo.WindowServer`.

**`defaults(1)`** ([man/defaults.1](man/defaults.1), in `otorongo-devtools`, installed in `bin/`) reads and writes these
files: `defaults read org.example.app`, `defaults write org.example.app size -int 12`, `defaults delete`, `read-type`,
`domains`, `export` and `import`. Not built: the global domain (`-g`), `-currentHost`, `find`, `rename`. A suite's file is
`<suite>.plist` (`UserDefaults(suiteName: "your.identifier")`). `UserDefaults.standard` of a bare program was measured to
write `<executable name>.plist` (a program called `u` made `u.plist`); what it writes for an application in a `.app` was
not verified, so use a suite where you need to know the domain.

## Notifications

- **In process:** the toolchain's `NotificationCenter`, block form only (see above). AppKit posts the usual
  `NSApplication.didFinishLaunchingNotification` family, window and text notifications; the `UndoManager` names are
  `Notification.Name.NSUndoManagerDidUndoChange` and the like.
- **Between programs:** `DistributedNotificationCenter` is Apple's name and shape (over `notifyd`), but Foundation here has
  none, so **AppKit declares it**: a tool that imports only Foundation cannot see it. The `object` is a `String` (the
  inherited center matches objects by identity, so strings are compared here). Observers hear their own program's posts too.
  Use `post(name:object:userInfo:)`; **`post(_:)` with a ready-made `Notification` stays in the process**, and so does any call
  through a `NotificationCenter`-typed reference. Delivery is on the main-actor thread, at its next turn.
- **Workspace:** `NSWorkspace.shared.notificationCenter` posts `didLaunchApplication`, `didTerminateApplication`,
  `didActivateApplication`, hide and unhide. `willLaunchApplication` is never posted; an application's launch is posted
  once it has a window or menus. The WindowServer tells the workspace what runs.

## Services

The Services menu works as in Jaguar. A provider declares `NSServices` in `Info.plist` (`NSMenuItem`, `NSMessage`,
`NSSendTypes`, `NSReturnTypes`, `NSKeyEquivalent`, `NSUserData` as `lsd` reads them); the application sets
`NSApp.servicesMenu`; a responder that can supply or take a selection implements `NSServicesMenuRequestor`
(`writeSelection(to:types:)`, `readSelection(from:)`) and `validRequestor(forSendType:returnType:)`.

**The provider's side is a real source difference.** On a Mac the runtime finds a method named by `NSMessage` on
`NSApp.servicesProvider`. Here there is no runtime, so the provider conforms to

```swift
public protocol NSServicesProviding: AnyObject {
    func performService(_ message: String, pasteboard: NSPasteboard, userData: String) throws
}
```

and gets the `NSMessage` as a string. Leave the result on `pasteboard`; throw to say why it cannot be done. Source that
provides services therefore needs a Mac-side `#if` for the other shape; there is no documented shim for it (the
two-SDK shim below does not cover it).

## Pasteboard, drag and drop

`NSPasteboard` has Apple's shape; the general pasteboard is shared through `pbs` and Wayland's selection. Named
pasteboards stay inside the process. Types are uniform type identifiers, with raw values taken from Apple's pages' type
identifiers (marked **Proposed** in the source until checked on a Mac).

Drag and drop is the modern shape: an `NSView` registers with `registerForDraggedTypes(_:)` and overrides the
`NSDraggingDestination` methods; a source calls `beginDraggingSession(with:event:source:)` with `NSDraggingItem`s.
Drags cross application boundaries over Wayland's data device. **Not there** (from the source's own list): file promises,
spring loading, dragging formations, enumerating a session's items, a drag image of more than the first item,
modifiers changing the operation, periodic updates while the pointer rests, and tables' and outlines' own dragging.
The source does not get `movedTo`, and `endedAt` reports where the drag began, because Wayland tells a source neither.

## Undo

`UndoManager` is Otorongo's (Foundation on the toolchain has none); `import AppKit` re-exports it, and its name and
shape are Apple's: `registerUndo(withTarget:handler:)`, `beginUndoGrouping()`, `undo()`, `setActionName(_:)`,
`canUndo`, `groupsByEvent`. **Not built:** `prepare(withInvocationTarget:)` (it needs invocation forwarding) and the
selector form `registerUndo(withTarget:selector:object:)`. Misuse that Apple answers with an exception (an unbalanced end,
undo with an explicit group open) traps here. Each `NSDocument` has its own `undoManager`, and responders find theirs through
the window and document, and Edit ▸ Undo and Redo (`undo:`, `redo:`) reach the key window, which answers for its
undo manager (a document window's is the document's) unless a text field or view answers first.

## Documents

`NSDocument`, `NSWindowController` and `NSDocumentController` are built: subclass `NSDocument`, override
`read(from:ofType:)` and `data(ofType:)`, and `makeWindowControllers()`; call `updateChangeCount(_:)`; the close button
shows the dirty dot and sheets ask where to save and whether to save before closing.

**Where it differs:** document types are registered **in code**, because the Info.plist's types are not read by the
document controller:

```swift
NSDocumentController.shared.registerDocumentType("public.rtf", extensions: ["rtf"]) { MyDocument() }
```

That is Otorongo's own method; Apple has none of this name, so a source that builds on both needs a Mac-side `#if` here.
(The file's header comment names `registerDocumentClass`, which does not exist; the code is the authority.) The
Info.plist's `CFBundleDocumentTypes` is what `lsd` reads, so that Finder and `open` can send a file to your app; the
two lists describe the same types and you keep them in step.

**Not built:** autosave and versions, printing, file wrappers, `NSUserActivity` and iCloud.

## Text and fonts

`NSTextView`, `NSTextStorage`, `NSLayoutManager`, `NSTextContainer` and rulers are built, with bidirectional layout
(UAX #9) and RTF read and write. The system font is Noto Sans in the place of Lucida Grande, and DejaVu Sans Mono for
Monaco ([decisions/system-font](decisions/system-font.md)); widths differ by about 1.4%, so do not compare pixels with a
Mac. Foundation's `NSAttributedString` is the toolchain's. It crashes if two runs hold different instances of an attribute
value of a Swift class that Otorongo does not control, unless the class derives from a CoreFoundation-registered class;
AppKit's own attribute values are arranged to avoid it, and **your own value class used as an attribute value still can**
([ADR-0003](adr/0003-framework-api-shape.md), amendment of 2026-12-02).

## What is not there

[API-COVERAGE](API-COVERAGE.md) is generated from the code and has the per-file notes; its "Absences" section is the
authority. In summary:

| Not there | Notes |
|---|---|
| Nib loading, `NSNib`, storyboards | build in code |
| Auto Layout, `NSStackView`, `NSViewController`, `NSTrackingArea` | autoresizing masks only |
| `NSMatrix`, `NSForm`, `NSComboBox`, `NSBitmapImageRep`, `NSPrintPanel` and printing | `NSImage`, `NSImageView` and `CGImage` are |
| `NSStatusBar` and `NSStatusItem` | the menu bar's extras are the shell's, not an application API |
| Key-value coding and observing, bindings, controllers | |
| `perform(_:with:)`, `NSSelectorFromString`, method swizzling, `@objc dynamic` | no runtime; actions and `NSServicesProviding` only |
| Layer-backed views and `CALayer`, Core Image | a view draws into its window's backing store |
| `.framework` loading, `ibtool`, AppleScript, Core Data, Core Text (the text system is internal) | |
| A second text container in a layout manager | only the first is laid out |
| Dock auto-hide | built (PHASE7 S7): slides off its edge and comes back when the pointer reaches the edge; holds no exclusive zone while hiding is on |
| Hot corners | act after a 0.3 s rest: the screen effect (the lock, with a password asked) and, set by hand, Exposé |
| `NSWorkspace.open` of non-file URLs | files only |

CoreGraphics is Quartz 2D over cairo: contexts, paths, colours, images, gradients, shadows and blend modes. There is no
`CGShading`, no PDF context, no `CGLayer`. Where a kit accepts something it cannot honour it says so once on standard
error ("`unsupported: …; … instead (first use only)`") rather than failing silently.

Look at a window in Otorongo and a Mac: the title bar, traffic lights and controls are drawn by the application (Aqua,
from a theme of draw lists), so they look the same under any compositor, and `NSWindow` positions are hints (a Wayland
client can neither read nor set its global position; `center()` is a request).

## The same source on a Mac

The goal ([ADR-0003](adr/0003-framework-api-shape.md), PHASE3 P3.9) is that an app written to this API builds
unmodified with Apple's toolchain. The only difference allowed is a **documented shim** for actions, and
`samples/TWO-SDK.md` lists all of it:

- action methods are `@IBAction`;
- selectors are `Selector("convert:")`, never `#selector`. A Mac build warns "use '#selector' instead"; that is expected;
- a class with actions carries `@Responder`. On Otorongo AppKit provides it; on a Mac it comes from
  `samples/otorongo-actions`, a package whose macro expands to nothing (the runtime dispatches). Each source file that uses
  it has `#if canImport(OtorongoActions) import OtorongoActions #endif`;
- the manifest chooses the dependency:

```swift
#if os(macOS)
let dependencies: [Package.Dependency] = [.package(path: "…/samples/otorongo-actions")]
let appKit: [Target.Dependency] = [.product(name: "OtorongoActions", package: "otorongo-actions")]
#else
let dependencies: [Package.Dependency] = [.package(path: "…/otorongo-appkit")]
let appKit: [Target.Dependency] = [.product(name: "OtoAppKit", package: "otorongo-appkit")]
#endif
```

Other things found by building on a Mac, which a Swift 6 source wants:

- mark delegates and helpers `@MainActor`; Apple's toolchain does not infer it from the delegate conformance as ours does;
- `String(format:)` is an unsafe call under `.strictMemorySafety()`, so the sample formats by hand;
- Apple declares `nextKeyView` `unowned(unsafe)`, so the Mac build needs `unsafe` in front of the assignment;
- a test target named for an Apple module (`CoreGraphics`, `AppKit`) passes
  `-Xfrontend -disable-cross-import-overlays` off Apple platforms (swift-testing's overlays exist only there);
- `samples/make-mac-app.sh` wraps the Mac build in an `.app` because macOS gives an unbundled executable no menu bar.

Where the shim does **not** reach, you need `#if canImport(ObjectiveC)`: the services provider (above) and document-type
registration. Anything the coverage table lacks does not compile natively, which is by design.

**State of the Mac half of the test** ([PHASE3](PHASE3.md) exit criterion 3, [HANDOFF](HANDOFF.md)): the action probe
passed on the owner's Mac; the owner's first Mac build of the sample (2026-11-29) completed and a screenshot shows it running, with 15 × 30
giving 450.00; a later Mac build (2026-12-17, per a comment in `Converter.swift`) found the `String(format:)` issue
above. What is still unreported is the console line, steps 3 to 7 of `samples/TWO-SDK.md`, and the API table's
Quick Help check. The sample's API table is itself unverified against Apple's documentation. Treat "builds on a Mac" as
shown for the sample, not for your app.

## Where to look next

- [API-COVERAGE](API-COVERAGE.md): what exists, per class, and what is absent.
- [design/FRAMEWORKS](design/FRAMEWORKS.md): how the pieces fit; its §3 predates the platform directory (it says
  `Contents/MacOS`).
- [design/SERVICES-IPC-BUNDLES](design/SERVICES-IPC-BUNDLES.md) §5: the bundle layout, including fat bundles.
- [man/otorongo-bundle.1](man/otorongo-bundle.1), [man/open.1](man/open.1), [man/otorongo-session.8](man/otorongo-session.8).
- [USER-GUIDE](USER-GUIDE.md): the desktop your application runs in.
