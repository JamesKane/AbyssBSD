# Tally

A document-based sample: an `NSDocument` subclass, an `NSTableView` of items, undo and redo of every change, and Save and
Open of a small JSON format (`.tally`).

| What | Where |
|---|---|
| File format, model | `Sources/Tally/ItemList.swift` (`{"format":"org.otorongo.samples.tally","items":[{"name":…,"quantity":…}],"version":1}`) |
| `NSDocument` with undo | `Sources/Tally/TallyDocument.swift` |
| The window, built in code | `Sources/Tally/TallyUI.swift` |
| Menus, Undo and Redo | `Sources/Tally/AppDelegate.swift` |
| What differs between the SDKs | `Sources/Tally/Shim.swift` |
| Document type (extension `tally`, role Editor, `NSDocumentClass`) | `Support/Tally/Info.plist` |

Type a name and press Return to add an item (the Add button is the default button); select rows and use Remove, **+** and
**−**; Edit ▸ Undo and Redo walk back through them; File ▸ Save writes the JSON. Double-clicking a `.tally` file in the
Finder (or `open fruit.tally`) opens it in Tally.

Where the two AppKits differ (all in `Shim.swift`, plus `MainActor.assumeIsolated` in `TallyDocument`'s read and write):
document classes are named in `Info.plist` on a Mac and registered in code on Otorongo; Apple's Save action is
`saveDocument:`, Otorongo's `save:`.

## Build and run on Otorongo

From the repository root (Swift 6 from the `swift6` package; strict memory safety is on and warnings of that kind are errors):

```sh
swift build -c release --package-path Packages/otorongo-samples --product Tally
otorongo-bundle --build-dir Packages/otorongo-samples/.build/release --product Tally \
    --identifier org.otorongo.samples.tally --output /usr/local/Applications \
    --document-type "name=Tally List;ext=tally;role=Editor;class=Tally.TallyDocument"
```

`otorongo-bundle` makes `Tally.app` (the program in `Contents/<platform>`, the theme resources in `Contents/Resources`).
`lsd` indexes `/usr/local/Applications` (or the folders in `OTO_APPLICATION_DIRS`) when it starts, so start a
new session, or run `open /usr/local/Applications/Tally.app`.

## Build and run on a Mac

Swift 6.2 or later and Xcode's SDK. From the repository root:

```sh
samples/make-mac-app.sh Tally        # builds build/Tally.app (adds `otorongo-actions`, whose @Responder does nothing there)
open build/Tally.app
```

A Mac build prints "use '#selector' instead" warnings: the sources spell actions `Selector("name:")`, which is how they
build on Otorongo (ADR-0003). See `samples/TWO-SDK.md` for the shim.

## Tests

`swift test --package-path Packages/otorongo-samples --filter TallyTests` (a fraction of a second; model and wiring only, no run loop).
