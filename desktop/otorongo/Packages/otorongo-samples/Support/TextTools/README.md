# TextTools

A Services provider and a Dock-menu sample. Other applications' Services menus list **TextTools ▸ Make Uppercase**,
**Make Lowercase**, **Sort Lines** (they replace the selection) and **Count Words** (it reports in TextTools' window). The
Dock menu over TextTools' icon adds **Show Log**, **Copy Last Result**, **Clear Log** and a **Run on Clipboard** submenu
(`applicationDockMenu(_:)`). TextTools' own Services menu lists other applications' services.

| What | Where |
|---|---|
| What each service does, the request log | `Sources/TextTools/TextTool.swift` |
| Window, menus, Dock menu | `Sources/TextTools/AppDelegate.swift` |
| How a request reaches the code on each SDK | `Sources/TextTools/Shim.swift` |
| `NSServices` entries | `Support/TextTools/Info.plist` on a Mac, `--service` flags on Otorongo (the `NSMessage` is the `TextTool` raw value) |

To try it: start another text application (TextEdit), select text, choose Services ▸ TextTools ▸ Make Uppercase. TextTools
is started by `lsd` if it is not running.

There is no menu extra: Otorongo has no `NSStatusBar`/`NSStatusItem` in its public API, so this sample is Services and the
Dock menu only.

What the SDKs do differently (`Shim.swift`): a Mac finds a provider method by the `NSMessage` through the Objective-C
runtime (`@objc func makeUppercase(_:userData:error:)`); Otorongo asks `NSApp.servicesProvider` once, through
`NSServicesProviding.performService(_:pasteboard:userData:)`. Both end in `AppDelegate.handle(message:text:)`.

## Build and run on Otorongo

From the repository root (Swift 6 from the `swift6` package; strict memory safety is on and warnings of that kind are errors):

```sh
swift build -c release --package-path Packages/otorongo-samples --product TextTools
otorongo-bundle --build-dir Packages/otorongo-samples/.build/release --product TextTools \
    --identifier org.otorongo.samples.TextTools --output /usr/local/Applications \
    --service "message=makeUppercase;menu=TextTools/Make Uppercase;port=TextTools;send=public.utf8-plain-text;return=public.utf8-plain-text;timeout=5000" \
    --service "message=makeLowercase;menu=TextTools/Make Lowercase;port=TextTools;send=public.utf8-plain-text;return=public.utf8-plain-text;timeout=5000" \
    --service "message=sortLines;menu=TextTools/Sort Lines;port=TextTools;send=public.utf8-plain-text;return=public.utf8-plain-text;timeout=5000" \
    --service "message=countWords;menu=TextTools/Count Words;port=TextTools;send=public.utf8-plain-text;timeout=5000"
```

`otorongo-bundle` makes `TextTools.app` (the program in `Contents/<platform>`, the theme resources in `Contents/Resources`).
`lsd` indexes `/usr/local/Applications` (or the folders in `OTO_APPLICATION_DIRS`) when it starts, so start a
new session, or run `open /usr/local/Applications/TextTools.app`.

## Build and run on a Mac

Swift 6.2 or later and Xcode's SDK. From the repository root:

```sh
samples/make-mac-app.sh TextTools        # builds build/TextTools.app (adds `otorongo-actions`, whose @Responder does nothing there)
open build/TextTools.app
```

A Mac build prints "use '#selector' instead" warnings: the sources spell actions `Selector("name:")`, which is how they
build on Otorongo (ADR-0003). See `samples/TWO-SDK.md` for the shim.

## Tests

`swift test --package-path Packages/otorongo-samples --filter TextToolsTests` (a fraction of a second; model and wiring only, no run loop).
