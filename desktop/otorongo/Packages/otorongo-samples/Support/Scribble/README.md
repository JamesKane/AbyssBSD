# Scribble

A drawing sample: an `NSView` that draws with CoreGraphics (`NSGraphicsContext.current?.cgContext`), follows the mouse
(press, drag, release; hover for the position read-out), takes drops, and has a tool pop-up, a colour well and a size slider.
Every shape is undoable.

| What | Where |
|---|---|
| Colours (text form, parsed as bytes), strokes, what a drop means | `Sources/Scribble/Drawing.swift` |
| The canvas: drawing, mouse, drag destination, undo | `Sources/Scribble/CanvasView.swift` |
| The window, controls, menus | `Sources/Scribble/AppDelegate.swift` |

Drag over the canvas to draw (Pencil, Line, Rectangle, Oval from the pop-up); the well and the slider set the pen; Clear and
Edit ▸ Undo take things back. **Drop** a picture file (`png`, `jpg`, `tiff`, `gif`) on the canvas to put it behind the
drawing, or drop text such as `#ff8800` to set the pen colour (the well follows).

What the SDKs do differently: Otorongo has no colour pasteboard type and `NSColor` is not `NSPasteboardWriting`, so a
colour is dropped as text rather than as a swatch from the colour panel; `NSColor` has no `redComponent` (`RGB.init(_:)` reads
`cgColor.components`); there is no `NSTrackingArea`, so hover works through `acceptsMouseMovedEvents` and the first responder;
Edit ▸ Undo is answered by the app delegate (Otorongo answers `undo:` in text responders only).

## Build and run on Otorongo

From the repository root (Swift 6 from the `swift6` package; strict memory safety is on and warnings of that kind are errors):

```sh
swift build -c release --package-path Packages/otorongo-samples --product Scribble
otorongo-bundle --build-dir Packages/otorongo-samples/.build/release --product Scribble \
    --identifier org.otorongo.samples.scribble \
    --info-plist Packages/otorongo-samples/Support/Scribble/Info.plist --output /usr/local/Applications
```

`otorongo-bundle` makes `Scribble.app` (the program in `Contents/<platform>`, the theme resources in `Contents/Resources`).
`lsd` indexes `/usr/local/Applications` (or the folders in `OTO_APPLICATION_DIRS`) when it starts, so start a
new session, or run `open /usr/local/Applications/Scribble.app`.

## Build and run on a Mac

Swift 6.2 or later and Xcode's SDK. From the repository root:

```sh
samples/make-mac-app.sh Scribble        # builds build/Scribble.app (adds `otorongo-actions`, whose @Responder does nothing there)
open build/Scribble.app
```

A Mac build prints "use '#selector' instead" warnings: the sources spell actions `Selector("name:")`, which is how they
build on Otorongo (ADR-0003). See `samples/TWO-SDK.md` for the shim.

## Tests

`swift test --package-path Packages/otorongo-samples --filter ScribbleTests` (a fraction of a second; model and wiring only, no run loop).
