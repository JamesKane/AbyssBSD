// SPDX-License-Identifier: BSD-2-Clause
//
// The places where Otorongo's AppKit and Apple's differ for a document app
// (samples/TWO-SDK.md, "Gaps"). Everything else in the target is the same
// source on both.
//
//  * Apple builds the document class from the bundle's Info.plist
//    (`CFBundleDocumentTypes` with `NSDocumentClass`); Otorongo's
//    NSDocumentController is told in code.
//  * Apple's action names for Save are `saveDocument:`, `saveDocumentAs:`
//    and `revertDocumentToSaved:`; Otorongo's NSDocument names its actions
//    `save:`, `saveAs:` and `revertToSaved:`.
//  * Apple opens an untitled document by itself at launch.

import AppKit

#if os(macOS)
let saveAction = Selector("saveDocument:")
let saveAsAction = Selector("saveDocumentAs:")
let revertAction = Selector("revertDocumentToSaved:")

@MainActor func registerDocumentTypes() {}
@MainActor func openFirstDocument() {}
#else
let saveAction = Selector("save:")
let saveAsAction = Selector("saveAs:")
let revertAction = Selector("revertToSaved:")

@MainActor func registerDocumentTypes() {
    NSDocumentController.shared.registerDocumentType(TallyDocument.typeName, extensions: ["tally"]) { TallyDocument() }
}
@MainActor func openFirstDocument() {
    if NSDocumentController.shared.documents.isEmpty { NSDocumentController.shared.openUntitledDocumentAndDisplay(true) }
}
#endif

#if !os(macOS)
// What Apple's NSDocumentController does for the delegate on a Mac: open the
// files it is given, and ask about each edited document before quitting.
extension AppDelegate {
    func application(_ sender: NSApplication, openFile filename: String) -> Bool {
        (try? NSDocumentController.shared.openDocument(withContentsOf: URL(fileURLWithPath: filename), display: true)) != nil
    }

    func applicationShouldTerminate(_ sender: NSApplication) -> NSApplication.TerminateReply {
        if quitApproved || !NSDocumentController.shared.hasEditedDocuments { return .terminateNow }
        NSDocumentController.shared.reviewUnsavedDocuments { [self] ok in
            guard ok else { return }
            quitApproved = true
            NSApp.terminate(nil)
        }
        return .terminateLater
    }

    func applicationShouldHandleReopen(_ sender: NSApplication, hasVisibleWindows flag: Bool) -> Bool {
        if !flag { NSDocumentController.shared.openUntitledDocumentAndDisplay(true) }
        return false
    }
}
#endif
