# otorongo-samples

Sample apps for the two-SDK test: the same sources build against Otorongo's AppKit and, on a Mac, Apple's. See [samples/TWO-SDK.md](../../samples/TWO-SDK.md) and [docs/PHASE3.md](../../docs/PHASE3.md) P3.9. They use public `AppKit` only (ARCHITECTURE §6.1).

| Sample | What it shows | README |
|---|---|---|
| CurrencyConverter | a form: fields, a default button, menus | (the two-SDK test, samples/TWO-SDK.md) |
| Tally | `NSDocument`, undo, `NSTableView`, a JSON file format, document types | [Support/Tally](Support/Tally/README.md) |
| Scribble | CoreGraphics drawing, the mouse, drag and drop, a colour well and a slider | [Support/Scribble](Support/Scribble/README.md) |
| TextTools | `NSServices` provider, Dock menu (`applicationDockMenu`) | [Support/TextTools](Support/TextTools/README.md) |

Each app has its `Info.plist` start in `Support/<App>/Info.plist`, used by `otorongo-bundle --info-plist` on Otorongo and by
`samples/make-mac-app.sh <App>` on a Mac. `tools/smoke/samples.sh` runs Tally, Scribble and TextTools as `.app`
bundles in a headless session.

## Where the SDKs differ (found by building these on both)

The sources are the same on both except the places below, each marked `#if os(macOS)` and kept in one small file
(`Shim.swift`) where it is more than a line:

| Gap | Otorongo | Apple | Where |
|---|---|---|---|
| Document types | `NSDocumentController.registerDocumentType(_:extensions:make:)` in code | `CFBundleDocumentTypes` + `NSDocumentClass` in Info.plist | Tally `Shim.swift`, `Support/Tally/Info.plist` |
| Save / Revert action names | `save:`, `saveAs:`, `revertToSaved:` | `saveDocument:`, `saveDocumentAs:`, `revertDocumentToSaved:` | Tally `Shim.swift` |
| Untitled document at launch, open files, quit review | the delegate does it | `NSDocumentController` does it | Tally `Shim.swift` |
| `NSDocument.read(from:ofType:)` / `data(ofType:)` isolation | main actor | nonisolated | `MainActor.assumeIsolated` in `TallyDocument` |
| Service provider | `NSServicesProviding.performService(_:pasteboard:userData:)` | `@objc` method per `NSMessage` | TextTools `Shim.swift` |
| `NSColor` components | no `redComponent`, `usingColorSpace` | both | `RGB.init(_:)` reads `cgColor.components` |
| Edit ▸ Undo / Redo | answered by text responders only | by the window | app delegates implement `undo:` / `redo:` |
| Colour drag | no colour pasteboard type; `NSColor` not `NSPasteboardWriting` | yes | Scribble drops text `#rrggbb` instead |
| Status item | no `NSStatusBar` | yes | not used; TextTools has no menu extra |
| `NSView.window` | plain | `unowned(unsafe)`: needs `unsafe` under strict memory safety | `CanvasView.mouseDown` |
| Mixed-case bundle identifier as a service provider | not found by `NSServices` (`carry` looks up `menus.<identifier>.` unslugged) | fine | use lower case; see `tools/smoke/samples.sh` |
