<!-- SPDX-License-Identifier: BSD-2-Clause -->

> **A review by a Fable agent, 2026-11-30,** asked for by the owner: "consult
> Fable on changes needed to meet the functionality and compatability with
> Cocoa and macOS". Kept as received. It is a reviewer's report, not a
> decision: its [V] marks are its own checks, and each Apple declaration is
> read again before public API changes on its word. What was done about it is
> in [PHASE4](../PHASE4.md).

# Cocoa compatibility review for Phase 4

Reviewed `phase4/s2-systemuiserver`. **The branch moved during the review**: it started at `916e9bc` and `c39d999` ("S2.6: clock and volume extras") landed part-way. That commit touches no AppKit source, so the line numbers below hold, and S2.6 is treated as built.

**Method.** Apple's shape comes only from developer.apple.com documentation JSON: 60-odd class pages with their collection pages, and about 90 member pages. Every public member of NSApplication, NSApplicationDelegate, NSWindow, NSWindowDelegate, NSPanel, NSView, NSResponder, NSMenu, NSMenuItem and NSEvent was diffed against those lists. For controls and graphics classes only the names were checked. Nothing was built or run.

**Marks.** **[V]** = read in code (file:line under `Packages/otorongo-appkit/Sources/AppKit/` unless a path is given) or on Apple's page (path under `developer.apple.com/documentation/`). **[M]** = from memory or inferred.

**Overall.** The roughly 250 existing members I compared are nearly all spelled right. The gaps are:
- a handful of wrong signatures;
- the application-level state Cocoa code assumes (activation, raising, Window menu, Hide Others, terminate-later);
- design points in the menu wire, the extras wire and the shell protocols that later stages build on.

## 1. Existing public API that differs from Apple's

Ranked by how likely ordinary app code is to hit it.

1. **Activation API is absent** [V grep: no `isActive`, `activate`, `setActivationPolicy`, `currentEvent`].
 - Apple has `activate()`, `activate(ignoringOtherApps:)`, `deactivate()`, `isActive`, `setActivationPolicy(_:) -> Bool`, `currentEvent`, and will/did BecomeActive/ResignActive notifications and delegate methods [V appkit/nsapplication, appkit/nsapplicationdelegate].
 - Nib-less apps routinely call `NSApp.setActivationPolicy(.regular)` and `NSApp.activate(ignoringOtherApps: true)` [M]; both are compile errors here.
2. **No `@main` entry.** Apple has `static func main()` on NSApplicationDelegate [V appkit/nsapplicationdelegate/main()]; it is absent here [V grep]. `@main class AppDelegate: NSObject, NSApplicationDelegate` does not compile.
3. **Standard menu selectors and slots are absent**: `hideOtherApplications(_:)`, `unhideAllApplications(_:)`, `arrangeInFront(_:)`, `miniaturizeAll(_:)`, `windowsMenu`, `servicesMenu`, `helpMenu` [V Apple lists; V absent in NSApplication.swift].
 - `NSApp.windowsMenu = m` fails to compile.
 - `Selector("hideOtherApplications:")` compiles, but the item stays grey because `_validated()` finds no target (NSMenu.swift:141-148).
4. **Menu validation needs a declared conformance.** `_validated()` asks only `t as? NSMenuItemValidation` (NSMenu.swift:146).
 - On a Mac an undeclared `validateMenuItem(_:)` is still honoured, as is `validateUserInterfaceItem(_:)` [M; Apple's NSUserInterfaceValidations page confirms it covers menu items, V].
 - Such code compiles on both and enables differently.
 - Fix: let `@Responder` table these two methods, and add NSUserInterfaceValidations.
5. **Delegate protocols carry `@MainActor` on the protocol.**
 - Apple's pages show `protocol X : NSObjectProtocol` with `@MainActor` on each method, not on the protocol [V nsapplicationdelegate, nswindowdelegate, nsmenuitemvalidation and member pages].
 - Here the protocols are `@MainActor … : AnyObject` (NSApplication.swift:14, NSWindow.swift:26, NSMenu.swift:35, NSControl.swift:161).
 - A conforming class is therefore wholly main-actor here and not on a Mac. Your Mac run agrees: the sample notes "Apple's toolchain did not infer it … as ours does" (`Packages/otorongo-samples/Sources/CurrencyConverter/AppDelegate.swift:13`).
 - Effect: source that builds here can fail isolation checks on a Mac. Fix: move `@MainActor` to the requirements.
 - Two limits to record: a subclass cannot add a delegate method its conforming base class omitted (extension defaults are bound at the conformance) [M], and `delegate.method?()` cannot compile.
6. **`NSWindow.backgroundColor`** is `NSColor?` (NSWindow.swift:89); Apple has `NSColor!` [V]. `window.backgroundColor.setFill()` fails here.
7. **`NSMenu.index(of:)`** returns `Int?` (NSMenu.swift:224); Apple returns `Int` [V].
8. **Read-only where Apple is settable** [V member pages]: `NSMenu.items` (`private(set)`, NSMenu.swift:159), `NSView.subviews`, `NSMenuItem.menu`. `menu.items = […]` is the common one.
9. **Key/main overrides are misnamed**: `becomeKeyWindow()`, `resignKeyWindow()`, `becomeMainWindow()`, `resignMainWindow()` (NSWindow.swift:253-273). Apple has `becomeKey()`, `resignKey()`, `becomeMain()`, `resignMain()` [V appkit/nswindow]. No other Swift source in `Packages` uses the old names [V grep].
10. **`NSView.mouse(_:in:)`** (NSView.swift:171) is `isMousePoint(_:in:)` at Apple [V].
11. **Terminate-later is missing.** `terminate(_:)` treats every reply but `.terminateNow` as cancel (NSApplication.swift:218-221), and there is no `reply(toApplicationShouldTerminate:)` [V]. An app returning `.terminateLater` can never quit.
12. **Panel flags do nothing.** `hidesOnDeactivate` is on NSPanel only (NSWindow.swift:666) and implemented nowhere [V grep]; Apple declares it on NSWindow [V]. `isFloatingPanel`, `becomesKeyOnlyIfNeeded` and `worksWhenModal` are also stored and unused.
13. **Missing members likely to be hit** [V in Apple's lists, V absent by grep]:
  - NSMenuItem: `image`, `toolTip`, `attributedTitle`, `isAlternate`, `indentationLevel`, `view`.
  - NSMenu: `delegate`.
  - NSWindow: `level`, `minSize`, `maxSize`, `setFrameAutosaveName(_:)`, `orderFrontRegardless()`, `toolbar`.
  - NSView: `menu`, `menu(for:)`, `visibleRect`, `toolTip`, `addSubview(_:positioned:relativeTo:)`.
  - Wrong types: `NSEvent.subtype` is `Int16` (Apple: `NSEvent.EventSubtype`); `currentEditor()` returns `AnyObject?` (Apple: `NSText?`); `NSButton(title:target:action:)` takes `AnyObject?` (Apple: `Any?`).
14. **Public names that are not Apple's**: `NSButtonCell.buttonTitle` and `buttonType` (NSButton.swift:29, 32), `NSScreen.menuBarHeight` (Graphics.swift:112). Make them SPI.
15. **Class isolation is stricter here than Apple's pages show.**
  - Apple's pages show `@MainActor` on NSResponder, NSWindow, NSView, NSCell, NSToolbar, NSToolbarItem and NSTableColumn.
  - They show none on NSMenu, NSMenuItem, NSScreen, NSGraphicsContext, NSCursor, NSColor, NSImage, NSBezierPath, NSFont, NSEvent, NSWorkspace, NSRunningApplication, NSPasteboard, NSStatusBar or NSStatusItem [V each class page].
  - Here NSMenu, NSMenuItem, NSScreen, NSGraphicsContext and NSCursor are `@MainActor` classes, and `NSColor.set()` and `NSEvent.window` are main-actor.
  - Effect: Mac code that builds a menu or reads `NSScreen.main` from a nonisolated context would not compile here.
  - Only the delegate protocols have a Mac run behind them, so do one Mac compile check (a nonisolated function that makes an `NSMenu`) before loosening these.
  - Give the new classes (NSWorkspace, NSRunningApplication, NSPasteboard) no isolation, as their pages show.

## 2. Behaviour the shell exposes to apps

1. **No application-level "active".**
 - `_backendActivated` only makes one window key (NSWindow.swift:353), so no active notification is ever posted and a windowless front app cannot learn it is in front.
 - `otorongo-application-v1` has only `hide`, `unhide` and `hidden` [V Protocols/otorongo-application-v1.xml]. It is still Proposed: add an `active` event and an `activate` request before it is accepted.
2. **`makeKeyAndOrderFront` cannot raise or focus a window that is already on screen.**
 - `orderFront` returns early when the window is ordered in (NSWindow.swift:220-222).
 - `makeKey()` changes only AppKit's own state (239-244).
 - `WindowBackend` has no raise or activate call [V WindowBackend.swift:45-65].
 - Effect: a "bring this window forward" command does nothing visible while AppKit reports it key, and the keyboard stays where the WindowServer left it. S3's reopen and the Window menu need this fixed.
3. **A windowless front app gets no keys** (PHASE4 §11 says so).
 - On a Mac, ⌘Q, ⌘N and ⌘O work with no window open [M].
 - The bar already mirrors every key equivalent (`otorongo-shell/Sources/MenuBarCore/MenuMirror.swift:79-91`).
 - Recommend: in that state the WindowServer hands unhandled key presses to the bar, which matches them and sends the verb. S3 at the latest; the Finder in S5 depends on it.
4. **A closed window that is not released cannot be used again.**
 - `close()` always unregisters the window (NSWindow.swift:289-294, NSApplication.swift:162).
 - A later `orderFront` maps a new surface, but input events are posted by window number (WaylandBackend.swift:354-417) and looked up in `NSApp.windows` (NSEvent.swift:44), which no longer has it.
 - So the reopened window should get no events (inferred from reading, not run). The About panel does exactly this (NSApplication.swift:318, 337): open it, close it, open it again.
 - Fix: unregister only when released, and ask `applicationShouldTerminateAfterLastWindowClosed` when the last visible window closes.
5. **Hide Others and Show All** from an app's own menu need requests on `otorongo-application-v1`, honoured only from the front application.
6. **Dynamic menus open stale.**
 - Apple's NSMenuDelegate has `menuNeedsUpdate(_:)`, `menuWillOpen(_:)`, `menuDidClose(_:)` and `numberOfItems(in:)` [V].
 - The bar opens a menu "at once from what it already has" (PHASE4 §11), so a menu filled in `menuNeedsUpdate` (Open Recent, a window list) would open stale or empty.
 - MenuWire needs an "about to open menu M" call that runs the delegate in the app before the existing `changed`.
7. **MenuWire's `Command` has no image** [V otorongo-ipc/Sources/OtoIPC/MenuModel.swift]. Dock menus and the Finder's menus need one; add it while the fixture corpus is small.
8. **Only ⌘-modified keys are tried against the main menu** (NSApplication.swift:399-402). Minor.
9. **Hide.** "Will" notifications arriving after a hide made by the shell is a deviation to record.

## 3. Later stages: shapes to get right first

### S2.6 extras (built) and NSStatusItem

- **What exists.** The wire carries order, title, two images, a menu and enablement, with one message back, `choose(verb)` [V OtoIPC/MenuExtraWire.swift]. Helpers are poll loops with no AppKit (`MenuExtras/ExtraRunner.swift`). The bar already accepts any process of the same user, up to 16 (`MenuBarCore/ExtraHost.swift`).
- **Apple's shape** [V appkit/nsstatusbar, nsstatusitem]:
- `class var system: NSStatusBar`
- `func statusItem(withLength: CGFloat) -> NSStatusItem`, `removeStatusItem(_:)`
- `NSStatusItem.variableLength`, `squareLength`
- `var button: NSStatusBarButton? { get }` (an NSButton subclass)
- `var menu: NSMenu?`, `var length: CGFloat`, `var isVisible: Bool`
- **What the wire cannot say yet**: a click on an item with no menu (the button's target and action), the item's length, and "about to open".
- **Recommendation**: don't make the classes public yet. Add those three to the wire now, while only two helpers speak it. A public NSStatusItem is then an AppKit-side client of the same wire, with no change to the bar.

### S3 Dock and launching

- **NSWorkspace** [V]:
- `class var shared`
- `var notificationCenter: NotificationCenter` (its own centre, not `.default`)
- `runningApplications`, `frontmostApplication`
- `open(_ url: URL) -> Bool`
- `openApplication(at:configuration:completionHandler:)`, also `async throws -> NSRunningApplication`
- `NSWorkspace.OpenConfiguration`
- `urlForApplication(withBundleIdentifier:)`
- `icon(forFile:) -> NSImage`
- the did-launch, terminate, activate, deactivate, hide and unhide notifications
- Use these, not the deprecated `launchApplication` family.
- **NSRunningApplication** [V]:
- `class var current`, `init?(processIdentifier: pid_t)`
- `bundleIdentifier`, `bundleURL`, `localizedName`, `icon`
- `isActive`, `isHidden`, `isTerminated`, `activationPolicy`
- `hide()`, `unhide()`, `terminate()`, `forceTerminate()`, `activate(options:)`, each returning `Bool`
- **Plan conflicts:**
1. Identity is the pid, and unprivileged apps need the list and its changes. `otorongo-shell-v1` is privileged and carries no bundle path [V XML]. `lsd`, which launches, should serve this to anyone.
2. `hide()`, `terminate()` and `activate()` act on other applications, which `otorongo-application-v1` rules out. Route them through `lsd` with a stated policy.
3. Polite quit, reopen, open-files and the Dock menu need a channel to every app. Today the only per-app service is made when `mainMenu` is set (NSApplication.swift:86-90). Make it an application service that also carries menus.
- **Delegate methods** [V]:
- `applicationDockMenu(_ sender: NSApplication) -> NSMenu?`
- `applicationShouldHandleReopen(_ sender: NSApplication, hasVisibleWindows: Bool) -> Bool`
- `application(_ application: NSApplication, open urls: [URL])`
- `application(_ sender: NSApplication, openFile filename: String) -> Bool`
- `application(_:openFiles:)`
- **Defaults.** There is no "does the delegate implement it" test natively, so chain them: `open urls` calls `openFiles`, which calls `openFile`, which returns false. Reopen defaults to true; the Dock menu to nil.
- **Also needed:** `NSApp.dockTile`, `requestUserAttention(_:) -> Int`, `applicationIconImage: NSImage!`.
- **Info.plist.** Add to SERVICES §5: `LSUIElement`, `LSBackgroundOnly`, `CFBundleDisplayName`, `CFBundlePackageType` (all on Apple's bundle-resources pages [V]). The first two give the activation policy that keeps extras helpers and SystemUIServer out of the Dock and ⌘-Tab [M for the mapping].

### S4 pasteboard and distributed notifications

- **NSPasteboard** [V]:
- `class var general`, `init(name:)`
- `clearContents() -> Int`, `declareTypes(_:owner:) -> Int`
- `setString(_:forType:) -> Bool`, `string(forType:) -> String?`, `data(forType:) -> Data?`
- `types: [PasteboardType]?`, `changeCount: Int`
- `writeObjects(_: [any NSPasteboardWriting]) -> Bool`
- `readObjects(forClasses: [AnyClass], options:) -> [Any]?`
- `NSPasteboard.PasteboardType` is a struct with `init(_ rawValue: String)` and `.string`, `.fileURL`, `.URL`, `.png`, `.tiff`, `.pdf`, `.rtf`, `.html`.
- **Fix from the start:**
- The API is synchronous and not main-actor, so the `pbs` client must work from any thread.
- A read inside the owning process must be answered in-process, or a lazy promise deadlocks.
- `changeCount` comes from `pbs`.
- Type raw values must equal Apple's, because code builds types from strings; the MIME mapping lives in `pbs`.
- `readObjects(forClasses:)` needs NSString, NSURL and NSImage to conform to NSPasteboardReading, and callers cast with `as? [URL]`. Whether that cast works on this Foundation is unchecked: spike it first.
- **DistributedNotificationCenter** is Foundation's name, a NotificationCenter subclass, with `class func default()`, `addObserver(_:selector:name:object:)` where `object` is `String?`, and `post(name:object:userInfo:)` [V foundation/distributednotificationcenter].
- Decide which module declares it. AppKit re-exports Foundation, so `import AppKit` code works and bare `import Foundation` code does not; record that.
- Decide how a selector reaches a method that takes a `Notification`. The action table holds `(target, sender)` (OtoRuntime.swift:23). Letting `@Responder` table `@IBAction func x(_ n: Notification)` also serves `NSWorkspace.notificationCenter`.

### S5 Finder classes

- **Hierarchy** [V]:
- NSScrollView : NSView, with `var contentView: NSClipView` (not optional) and `documentView: NSView?`
- NSClipView : NSView
- NSScroller : NSControl
- NSTableView : NSControl
- NSOutlineView : NSTableView
- `NSTableColumn(identifier: NSUserInterfaceItemIdentifier)`
- **Table and outline** [V]:
- `weak var dataSource: (any NSTableViewDataSource)?`
- `weak var delegate: (any NSTableViewDelegate)?`, which refines NSControlTextEditingDelegate
- `numberOfRows(in:) -> Int`
- `tableView(_:objectValueFor:row:) -> Any?`
- `outlineView(_:child:ofItem: Any?) -> Any`
- `outlineView(_:isItemExpandable: Any) -> Bool`
- `item(atRow:) -> Any?`
- **Owner decision: cell-based or view-based tables.** FRAMEWORKS §1 lists view-based tables as out, but ADR-0003's amendment removed the ceiling, and Apple has `tableView(_:viewFor:row:) -> NSView?` [V]. Adding row views to a cell-drawing table later is a rewrite. I recommend an internal row/cell-view structure that serves both.
- **Outline item identity.** Items are `Any`. Fix the rule now: the Hashable value if there is one, else object identity. The Finder's model will be built on it.
- **Dragging: use the current API** [V]:
- `registerForDraggedTypes(_:)`
- `beginDraggingSession(with:event:source:) -> NSDraggingSession`
- `NSDraggingItem(pasteboardWriter:)`
- `draggingSession(_:sourceOperationMaskFor:) -> NSDragOperation`
- `draggingEntered(_ sender: any NSDraggingInfo) -> NSDragOperation`
- `performDragOperation(_:) -> Bool`
- `NSDragOperation` is an option-set struct, so it goes in `CAppKit.h`.
- **Plan conflict.** SERVICES §4 lists "drag" among `pbs`'s pasteboards. A drag's data travels on the app's own data-device connection, not through `ext-data-control` [M], so the drag pasteboard must be backed in-process.
- **NSToolbar** [V]:
- `@MainActor class NSToolbar : NSObject`, `init(identifier:)`
- `toolbar(_:itemForItemIdentifier:willBeInsertedIntoToolbar:) -> NSToolbarItem?`
- `toolbarDefaultItemIdentifiers(_:)`
- `NSToolbarItem(itemIdentifier:)`
- It changes `frameRect(forContentRect:)`.
- **NSView groundwork.** `setNeedsDisplay(_:)` discards its rectangle (NSView.swift:202), and there is no `visibleRect`, `scroll(_:)`, `enclosingScrollView` or `menu(for:)` [V]. Real dirty rectangles and clipping should be S5's first item.
- **Alerts.** The Finder will want an alert or sheet (Empty Trash), which PHASE4 §2 leaves to Phase 5 [M].

## 4. Priorities

**Must change now** (cheap now, costly once more code depends on it):
1. Rename the four key/main methods and `isMousePoint`; `index(of:) -> Int`; `backgroundColor: NSColor!`; settable `items` and `subviews`; SPI for `buttonTitle`, `buttonType`, `menuBarHeight`.
2. Keep a non-released closed window registered (§2.4), and give the backend a raise/activate call (§2.2).
3. Before `otorongo-application-v1` is accepted: `active`, `activate`, front-only `hide_others` and `show_all`. Then the AppKit activation API and the two hide actions.
4. `NSApplicationDelegate.main()`; `@MainActor` moved from the delegate protocols to their requirements.
5. Extras wire: click, about-to-open, length.
6. MenuWire: image field and about-to-open, with `NSMenu.delegate`.

**With its stage:**
- **S3:** an application service independent of the main menu; `lsd` as the unprivileged source of running applications; terminate-later; keys for a windowless front app; the reopen, open-URLs and Dock-menu chain; `windowsMenu` and `arrangeInFront`; activation-policy plist keys; undeclared `validateMenuItem`.
- **S4:** thread-safe synchronous pasteboard; type raw values; selector observers; the `as? [URL]` spike.
- **S5:** the table decision; item identity; dirty rectangles; in-process drag pasteboard; toolbar.

**Can wait:** `NSEvent.subtype`, `currentEditor() -> NSText?`, `NSButton` target `Any?`, non-⌘ key equivalents, Services, NSPanel's unused flags (mark them unimplemented).

**Deviations to record:**
- Delegate protocols are not `NSObjectProtocol` and have no optional-call syntax.
- A subclass can't add a delegate method its base class omitted.
- Actions and observers reach only `@IBAction` methods of `@Responder` classes.
- "Will" hide notifications arrive after a hide made by the shell.
- `DistributedNotificationCenter` comes through AppKit, not bare Foundation.
- Class isolation is stricter than Apple's pages, until the Mac check.

**Mac one-liners that would settle the [M] items that steer design:**
- Does a nonisolated function that makes an `NSMenu` compile?
- Is an undeclared `validateMenuItem` called?
- What is `NSPasteboard.PasteboardType.string.rawValue`?
- Is a closed window with `isReleasedWhenClosed = false` still in `NSApp.windows`?

## Not reached

- Signature-level checks of NSCell, NSControl, NSButton, NSTextField, NSPopUpButton, NSSlider, NSBox, NSColor, NSFont, NSImage and NSBezierPath (names only), and the enum raw values in `CAppKit.h`.
- MenuTracking's tracking behaviour, the WindowServer sources, `otorongo-ipc` beyond the menu model and extras wire, loginwindow, and S6.
- What this toolchain's Foundation offers for selector observers, `DistributedNotificationCenter` and NSURL-to-URL casts.
- Two Apple pages did not fetch (`NSColor.init(cgColor:)`, `NSImage.init(cgImage:size:)`), so their failability is unchecked.
- Every "fails to compile" and "gets no events" is from reading declarations and code, not from a build or run.
- No repository file was changed; fetched pages are in the session scratchpad only.
