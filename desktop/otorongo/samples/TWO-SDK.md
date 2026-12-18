# The two-SDK test: Currency Converter

Phase 3's exit criterion 3 ([PHASE3.md §1.1](../docs/PHASE3.md)): the same
source builds and runs on a Mac with Apple's toolchain and on Otorongo, and
behaves the same. The sample is
[`Packages/otorongo-samples`](../Packages/otorongo-samples): three Swift
files, no nib.

## The shim (all of it)

ADR-0003's Phase 0 amendment, proven on a Mac by
[`action-probe`](action-probe/) (PHASE3 P3.0b):

- action methods are declared `@IBAction`;
- selectors are written `Selector("convert:")`, never `#selector` (Swift
  without Objective-C interop has no `#selector`); a Mac build warns "use
  '#selector' instead", which is expected;
- a class with actions carries `@Responder`. On Otorongo, AppKit provides
  it and builds the class's action table; on a Mac it comes from
  [`otorongo-actions`](otorongo-actions/) and expands to nothing, because
  the Objective-C runtime dispatches. Each source file that uses it has
  `#if canImport(OtorongoActions) import OtorongoActions #endif`;
- the package manifest chooses the dependency: Otorongo's AppKit natively,
  `otorongo-actions` on macOS. Nothing else in the sources differs.

## The Mac half (the owner)

On a Mac with Xcode, or the Swift 6 toolchain, installed, from the
repository root:

```sh
# 0. A bare build first, and please send its full output: the sample builds
#    in Swift 6 language mode (tools 6.2), so this is the first time Apple's
#    actor-isolation rules meet it. The action probe built in Swift 5 mode.
swift build --package-path Packages/otorongo-samples

# Then the bundle and the run:
samples/make-mac-app.sh
open build/CurrencyConverter.app
```

Then check each step, and note anything that differs:

1. A window titled "Currency Converter" appears with three labelled fields
   (Exchange Rate per $1, Dollars to Convert, Amount in Other Currency), a
   separator line and a Convert button drawn as the default (pulsing blue)
   button. The zoom button is disabled (the window isn't resizable).
2. The rate field has the keyboard focus. Type `0.92`, press Tab, type
   `250`, press Return. The amount shows `230.00`, and the rate field's text
   is selected again. (The console shows `converted 230.00`.)
3. Tab and Shift-Tab move between the rate and the dollars fields only.
4. In the rate field: ⌘A selects all, ⌘C copies; Tab to the dollars field;
   ⌘V pastes. Return converts with the pasted value.
5. The Edit menu: with nothing selected, Cut and Copy are disabled; with a
   selection they are enabled; Select All is disabled in an empty field.
6. Application menu → About CurrencyConverter shows a small panel with the
   name and "Version 1.0 (1)". ⌘H hides the app; clicking it in the Dock
   brings it back. Window → Minimize (⌘M) minimises the window.
7. ⌘Q quits. Closing the window also quits (a one-window utility).

Please report the full build output (warnings included) and any step that
behaved differently, as for the action probe.

## What must match, and what may not

- **Must match:** what each step above shows and does, the menus' titles,
  key equivalents and enablement, the converted value.
- **Excluded:** where the window appears (PHASE3 P3.4: a Wayland client
  can neither read nor set its global position, so `center()` is a hint
  Otorongo's WindowServer may place differently); the default button's
  pulse (Otorongo draws it still, `refcheck/default-button-pulse.md`); the
  About panel's exact look (Otorongo's is unverified, and a Mac's has the
  app icon); hiding and unhiding, which on Otorongo has no Dock until
  Phase 4; fonts (Otorongo uses Noto Sans, docs/decisions/system-font.md).

## The Otorongo half (CI)

`Packages/otorongo-integration`'s `SampleTests` run the same binary under a
headless WindowServer with virtual input: steps 2 and 4 by keyboard, and a
stand-in for the Phase 4 menu bar that finds the app's menus through
`otorongo-menu-v1` and describes, validates (step 5) and activates them
over MenuWire, ending with Quit (step 7).

## The API it uses

Every class and method below existed in **Mac OS X 10.2** and exists in
today's SDK; the Swift spelling is the modern SDK's, with the Jaguar
Objective-C name beside it. From Apple's public AppKit and Foundation
documentation and the class lists of Jaguar's Cocoa, not from any header
or sample source. *Owner check on the Mac: Xcode's Quick Help gives each
symbol's availability; anything marked later than 10.2 is a finding.*

| Swift (modern SDK) | Objective-C (Jaguar) | Since |
|---|---|---|
| `NSApplication.shared`, `run()`, `delegate`, `mainMenu` | `+sharedApplication`, `-run`, `-setDelegate:`, `-setMainMenu:` | 10.0 |
| `NSApplicationDelegate.applicationDidFinishLaunching(_:)` | `-applicationDidFinishLaunching:` | 10.0 (an informal protocol until 10.6; the formal protocol is today's spelling) |
| `applicationShouldTerminateAfterLastWindowClosed(_:)` | `-applicationShouldTerminateAfterLastWindowClosed:` | 10.0 |
| `terminate(_:)`, `hide(_:)`, `orderFrontStandardAboutPanel(_:)` | `-terminate:`, `-hide:`, `-orderFrontStandardAboutPanel:` | 10.0 |
| `NSWindow(contentRect:styleMask:backing:defer:)` with `.titled`, `.closable`, `.miniaturizable`, `.buffered` | `-initWithContentRect:styleMask:backing:defer:`, `NSTitledWindowMask` … `NSBackingStoreBuffered` | 10.0 |
| `title`, `contentView`, `center()`, `makeKeyAndOrderFront(_:)`, `initialFirstResponder`, `performMiniaturize(_:)` | `-setTitle:`, `-contentView`, `-center`, `-makeKeyAndOrderFront:`, `-setInitialFirstResponder:`, `-performMiniaturize:` | 10.0 |
| `NSView.addSubview(_:)`, `nextKeyView` | `-addSubview:`, `-setNextKeyView:` | 10.0 |
| `NSTextField(frame:)`, `stringValue`, `doubleValue`, `alignment` (`.right`), `isEditable`, `isSelectable`, `isBezeled`, `isBordered`, `drawsBackground`, `selectText(_:)` | `-initWithFrame:`, `-setStringValue:`, `-doubleValue`, `NSRightTextAlignment`, `-setEditable:` … `-selectText:` | 10.0 |
| `NSButton(frame:)`, `title`, `bezelStyle` (`.rounded`), `keyEquivalent`, `target`, `action` | `-initWithFrame:`, `-setTitle:`, `NSRoundedBezelStyle`, `-setKeyEquivalent:`, `-setTarget:`, `-setAction:` | 10.0 |
| `NSBox(frame:)`, `boxType` (`.separator`) | `-initWithFrame:`, `NSBoxSeparator` | 10.0 |
| `NSMenu(title:)`, `addItem(_:)`, `addItem(withTitle:action:keyEquivalent:)`, `NSMenuItem(title:action:keyEquivalent:)`, `NSMenuItem.separator()`, `submenu` | `-initWithTitle:`, `-addItem:`, `-addItemWithTitle:action:keyEquivalent:`, `-initWithTitle:action:keyEquivalent:`, `+separatorItem`, `-setSubmenu:` | 10.0 |
| Edit actions `cut(_:)`, `copy(_:)`, `paste(_:)`, `selectAll(_:)` (nil-target, to the field editor) | `-cut:`, `-copy:`, `-paste:`, `-selectAll:` (NSText) | 10.0 |
| `NSRect`, `Selector("…")`, `@IBAction` | `NSRect`, `SEL`, `IBAction` | 10.0 |
| Foundation: `String(format:)`, `FileHandle.standardOutput`, `Data`, `Notification` | `+stringWithFormat:`, `+fileHandleWithStandardOutput`, `NSData`, `NSNotification` | 10.0 |
