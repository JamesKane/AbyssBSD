# Spike (c): one Swift source, two ABIs (ObjC interop)

- Status: **Done (static evidence)**. 2026-11-27.
- Question: [PERSONALITY-BRIDGE §3.2](../PERSONALITY-BRIDGE.md),
  [ADR-0003](../adr/0003-framework-api-shape.md). Can Otorongo's Swift
  framework source be compiled for `x86_64-apple-macosx` and
  `arm64-apple-macosx` so that its public classes become real Apple-ABI
  Objective-C classes (`NSWindow`, `NSView`, `NSButton`, with Cocoa's
  selectors)? Can a Mach-O ObjC program link against them? And can this be
  done with open-source parts only, with no Apple SDK?
- Code: [`spikes/objc-interop/`](../../spikes/objc-interop/). `build.sh`
  reproduces everything below, and `evidence.sh` prints the evidence.
- Re-run 2026-11-28 after the Phase 0/1 review. The first `build.sh` piped
  each compile through `grep … || true`, so a failed compile could not stop
  it. Now every step's own status counts, and every step passes, so the
  evidence stands. The re-run also gives a new window a content view, so the
  caller's `addSubview:` reaches a real view. It also makes
  `NSButton.performClick` skip a target without the action, as Cocoa does.

## Verdict

**Option A works, with caveats.** It is confirmed statically on both
triples; nothing has run on an Objective-C runtime yet.

From one Swift source file (`Sources/AppKitSlice.swift`):

- **Natively on Linux** (Swift 6.3.1, no ObjC interop), it builds, runs,
  and does target–action and delegation through a selector table.
- **On both Apple triples**, it builds into a Mach-O dylib with no undefined
  symbols. The dylib exports `_OBJC_CLASS_$_NSWindow`, `NSView`, `NSButton`
  and `NSResponder` (plus metaclasses), and the `NSWindowDelegate` protocol.
  The selectors are exactly AppKit's: `initWithContentRect:styleMask:backing:defer:`,
  `initWithFrame:`, `addSubview:`, `setTarget:`/`setAction:`, `performClick:`,
  `performClose:`, `makeKeyAndOrderFront:`, `setDelegate:`,
  `windowShouldClose:`.
- **A Mach-O ObjC program** written Cocoa-style (`[[NSWindow alloc]
  initWithContentRect:…]`, `@selector(buttonPressed:)`, ARC) compiles and
  links against that dylib. Its `_OBJC_CLASS_$_NSWindow` and `NSButton`
  imports bind to `libAppKitSlice`, and `NSObject` and the runtime calls bind
  to `libobjc`.
- **Option B**, a C-ABI facade via `@_cdecl`, also builds and links for both
  triples, so the fallback is real. The evidence does not call for it.

**ADR-0003 can move from "Proposed, pending spike" to Accepted**, with the
amendments in §5.

## Method and versions

| Piece | What | Licence / provenance |
|---|---|---|
| Compiler | swiftly `swift-6.3.1-RELEASE`, Linux x86_64 host | Apache-2.0 |
| macOS stdlib | `usr/lib/swift/macosx` (Swift, `_Concurrency` modules; `libswiftCore.dylib`, `libswift_Concurrency.dylib`) extracted **as data** from swift.org's `swift-6.3.1-RELEASE-osx.pkg` (SHA-256 `6e31d669…2f82c8`) | Apache-2.0 with Runtime Library Exception |
| ObjC headers | `spikes/objc-interop/sdk/`: our own `objc.h`, `NSObject.h`, `ObjectiveC` module map, `CGGeometry.h`, `SDKSettings.json`, and `.tbd` link stubs for `libobjc` and `libSystem` | BSD-2-Clause, written from public ABI knowledge. No Apple SDK headers, no objc4 (APSL), no GPL. |
| ObjectiveC overlay | `spikes/objc-interop/overlay/ObjectiveC.swift`: our own `Selector`, `ObjCBool` and the BOOL bridging hooks | BSD-2-Clause |
| ObjC/C compiler | the toolchain's clang 21 | Apache-2.0 |
| Linker | Fedora `lld` 22.1.8 (`/usr/bin/ld64.lld`). The `lld` in the swiftly 6.3.1 toolchain refuses Mach-O: "does not support linking for platform macOS". | Apache-2.0 |

Swift flags for the Apple build (from `build.sh`):

```sh
swiftc -swift-version 6 -target x86_64-apple-macosx13.0 \
  -resource-dir $TC/usr/lib/swift -sdk spikes/objc-interop/sdk \
  -I Sources/AppKitTypes -D OTO_OBJC \
  -Xfrontend -disable-objc-attr-requires-foundation-module \
  -parse-as-library -module-name AppKitSlice -emit-module ... -c Sources/AppKitSlice.swift
ld64.lld -dylib -arch x86_64 -platform_version macos 13.0 13.0 ... \
  libswiftCore.dylib libswift_Concurrency.dylib sdk/usr/lib/libobjc.tbd sdk/usr/lib/libSystem.tbd
```

## Evidence (trimmed `evidence.sh` output; arm64 is identical apart from symbol counts)

```
== x86_64
libAppKitSlice.dylib: Mach-O 64-bit x86_64 dynamically linked shared library, flags:<NOUNDEFS|DYLDLINK|TWOLEVEL|NO_REEXPORTED_DYLIBS>
caller:               Mach-O 64-bit x86_64 executable, flags:<NOUNDEFS|DYLDLINK|TWOLEVEL|PIE>
libFacadeB.dylib:     Mach-O 64-bit x86_64 dynamically linked shared library ...
-- ObjC classes exported by libAppKitSlice.dylib
_OBJC_CLASS_$_NSButton  _OBJC_CLASS_$_NSResponder  _OBJC_CLASS_$_NSView  _OBJC_CLASS_$_NSWindow
_OBJC_METACLASS_$_NSButton  _OBJC_METACLASS_$_NSResponder  _OBJC_METACLASS_$_NSView  _OBJC_METACLASS_$_NSWindow
-- selectors in __objc_methname
init dealloc performSelector:withObject: windowShouldClose: title frame nextResponder setNextResponder:
setFrame: initWithFrame: addSubview: tag isHidden setIsHidden: subviews target setTarget: action setAction:
titleLength setTitleLength: performClick: delegate setDelegate: setContentView:
initWithContentRect:styleMask:backing:defer: isVisible performClose: makeKeyAndOrderFront: engine
-- the ObjC caller's class imports and where they bind
_OBJC_CLASS_$_NSObject -> libobjc        _OBJC_METACLASS_$_NSObject -> libobjc
_OBJC_CLASS_$_NSWindow -> libAppKitSlice _OBJC_CLASS_$_NSButton -> libAppKitSlice
_objc_alloc, _objc_msgSend, _objc_release, _objc_storeStrong, _objc_retainAutoreleasedReturnValue -> libobjc
```

The generated ObjC header (`-emit-objc-header-path`) shows Cocoa's shape:

```objc
SWIFT_CLASS_NAMED("NSWindow")
@interface NSWindow : NSResponder
@property (nonatomic, weak) id <NSWindowDelegate> _Nullable delegate;
@property (nonatomic, strong) NSView * _Nullable contentView;
- (nonnull instancetype)initWithContentRect:(CGRect)contentRect styleMask:(NSWindowStyleMask)style
    backing:(NSUInteger)bufferingType defer:(BOOL)flag OBJC_DESIGNATED_INITIALIZER;
- (IBAction)performClose:(id _Nullable)sender;
```

Native run, from the same source:

```
clicks: 2 responds performClose: true
visible after performClose: false
```

## 1. What a personality `libobjc` must provide

These are the slice's and the caller's ObjC imports. This is the start of
the D2 `libobjc` conformance list:

`_objc_msgSend`, `_objc_msgSendSuper2`, `_objc_alloc`, `_objc_allocWithZone`,
`_objc_opt_self`, `_objc_retain`, `_objc_release`, `_objc_autorelease`,
`_objc_autoreleaseReturnValue`, `_objc_retainAutoreleasedReturnValue`,
`_objc_storeStrong`, `_sel_registerName`, `__objc_empty_cache`, and the root
class `NSObject` (`_OBJC_CLASS_$_NSObject`, `_OBJC_METACLASS_$_NSObject`).
`NSObject` belongs to libobjc, not Foundation.

The runtime must also accept Swift-emitted classes: `class_ro_t` with the
Swift flag, `__objc_imageinfo` flags `0x740` ("Swift 5 or later"), and Swift
classes that are not `@objc` but still appear in `__objc_classlist` as
subclasses of `_TtCs12_SwiftObject` (the internal `WindowEngine` shows up
there, as on macOS).

## 2. What the Swift runtime side imports

- `libswiftCore` exports `_OBJC_CLASS_$__TtCs12_SwiftObject` (on Darwin
  `SwiftObject` lives in libswiftCore).
- Runtime entry points: `swift_allocObject`, `swift_retain`/`release`,
  `swift_unknownObject{Retain,Release,WeakInit,WeakAssign,WeakLoadStrong,WeakDestroy}`,
  `swift_dynamicCastObjCClass`, `swift_getForeignTypeMetadata`,
  `swift_getTypeByMangledNameInContext`, `swift_isaMask`,
  `swift_bridgeObject{Retain,Release}`, and others.
- 56 (x86_64) / 54 (arm64) mangled stdlib symbols.
- `libswift_Concurrency`: every `@MainActor` method's ObjC thunk calls
  `swift_task_checkExpectedExecutor`-class entry points (`_checkExpectedExecutor`,
  `MainActor.shared`). The personality therefore needs the Swift
  concurrency runtime, and a main executor tied to the AppKit run loop.
- The personality can ship swift.org's macOS `libswiftCore.dylib` /
  `libswift_Concurrency.dylib` (Apache-2.0), which is what the personality
  design already plans (§5.2). Those binaries link Apple's `libobjc` and
  `libSystem` by install name, so the personality's versions must satisfy them
  too. That set is larger than this spike's and has not been measured.

## 3. Findings that shape the API (the important part)

1. **Classes need `@objc(Name) @objcMembers`.** Without `@objc(NSWindow)`,
   a Swift class's ObjC runtime name is mangled (`_TtC11AppKitSlice8NSWindow`).
   `@objcMembers` saves annotating every member.
2. **Conditional attributes work (SE-0367).** This compiles natively and
   for Apple triples:
   ```swift
   #if OTO_OBJC
   @objc(NSWindow) @objcMembers
   #endif
   @MainActor
   open class NSWindow: NSResponder { ... }
   ```
   It is the only `#if` a class needs. Native builds reject `@objc` and
   `@objcMembers` outright ("Objective-C interoperability is disabled").
3. **`@IBAction` is portable.** It compiles natively without interop,
   implies `@objc` on Apple triples, and in Swift 6 makes the method
   `@MainActor`. Actions should be declared with `@IBAction`, exactly as Mac
   developers already do.
4. **`#selector` is not portable; `Selector("name:")` is.** Natively,
   "`#selector` can only be used with the Objective-C runtime". On Apple
   triples the clang importer maps `SEL` onto the overlay's `Selector`, so the
   string spelling works on both. **This is the "one documented shim" of the
   two-SDK test.**
5. **`@objcMembers` silently drops non-representable members.** A Swift
   `OptionSet` parameter made `initWithContentRect:styleMask:backing:defer:`
   vanish from the ObjC side without an error. The fix is to declare option
   sets and enums in a C header (`Sources/AppKitTypes/AppKitTypes.h`) with
   an `NS_OPTIONS` macro. Both builds import that header. Natively it imports
   as a Swift `OptionSet` **only if** the macro is literally named
   `NS_OPTIONS`/`CF_OPTIONS` and uses the C form swift-corelibs uses
   (`int __NS_OPTIONS_x; enum attrs X : T; typedef enum X X; enum X : T`).
   **Rule: framework enums and option sets live in C headers.** That matches
   AppKit, where they are `NS_ENUM`/`NS_OPTIONS` too.
6. **`String` is not exported without an ObjC Foundation.** `var title:
   String` produced an ivar but no `title`/`setTitle:`, because `String` is
   ObjC-representable only through Foundation's `NSString` bridging. The
   personality's ObjC Foundation (or at least `NSString` plus
   `String: _ObjectiveCBridgeable`) is a **prerequisite** for any real
   AppKit API. This ties ADR-0003 to the personality's APSL decision (Q1).
   It was not prototyped here.
7. **Swift names sometimes differ from Cocoa selectors.** `var isHidden`
   becomes `isHidden`/`setIsHidden:`, but AppKit's property is `hidden`,
   with getter `isHidden` and setter `setHidden:`. Such members need
   `@objc(hidden)`-style renames inside the same `#if OTO_OBJC` pattern (per
   member). A checker that diffs our generated ObjC header against Apple's
   *documented* selectors would catch these.
8. **Geometry.** On Apple triples, `CGRect`/`CGFloat` must come from a C
   header to be ObjC-representable; natively they come from swift-corelibs
   Foundation. The spike's header uses `typedef double CGFloat`, whereas real
   Apple Swift code sees `CGFloat` as a struct from the CoreGraphics overlay.
   The personality's `CoreGraphics` overlay has to provide that struct for
   source compatibility.
9. **`-disable-objc-attr-requires-foundation-module`** is needed only
   because the spike has no `Foundation`. The real personality build will
   import its Foundation and will not need it.
10. **The native selector table is real work.** Natively, every class
    registers its actions (`_registerActions`) inside a `#if !OTO_OBJC`
    block in the class body. Overrides are not allowed in extensions.
    Generating this is spike (b)'s question (macros).

## 4. Caveats: what is NOT shown

- **Nothing ran.** There is no Darwin-ABI ObjC runtime here, so method
  dispatch, `objc_msgSendSuper2` into Swift initializers, weak references,
  ARC interplay and `@MainActor` executor checks are unexercised. The
  first runtime evidence will come from the AbyssBSD-Rust personality's D2
  (`libobjc` + `dyld`), or from a Mac.
- **Version lock.** The compiler must match the macOS stdlib's binary
  modules exactly: Swift 6.4.1 refuses "module compiled with Swift 6.3.1".
  Rebuilding from the shipped `.swiftinterface` files might remove the lock.
  That is untested.
- **Only three classes and a protocol.** No categories, class
  properties, `NSCoding`, `NSCopying`, blocks or KVO.
- **No Foundation.** Every `String`, `URL` or `Data` in the public API depends
  on the ObjC Foundation question (finding 6).
- **The caller declares the interfaces by hand.** A real SDK ships
  `AppKit.h`. The Swift-generated header is too Swift-specific
  (`SWIFT_CLASS_NAMED`, `_Nullable` macros) to stand in for it.

## 5. What this means for ADR-0003

Accept, with these amendments:

1. Every public class carries `#if OTO_OBJC @objc(ExactName) @objcMembers
   #endif`; every public `@objc` protocol carries `@objc(ExactName)`.
2. Actions are declared with `@IBAction`; selectors in API and samples are
   spelled `Selector("name:")`, never `#selector`.
3. Enums and option sets come from C headers using `NS_ENUM`/`NS_OPTIONS`
   (the C form in `AppKitTypes.h`).
4. Members whose Swift name differs from the Cocoa selector get an explicit
   `@objc(selector)` in the same conditional block. A header-diff check is
   added to CI once the personality build exists.
5. The ObjC face depends on an ObjC `Foundation` (`NSString` bridging) from
   the personality. This is recorded as a dependency on its APSL decision.
6. The two-SDK test's documented shim is: `Selector("…")` instead of
   `#selector`, and the native action-registration block (or whatever
   spike (b) replaces it with).
