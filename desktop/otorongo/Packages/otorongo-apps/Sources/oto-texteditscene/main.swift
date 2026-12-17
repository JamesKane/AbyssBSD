// SPDX-License-Identifier: BSD-2-Clause
//
// oto-texteditscene: a TextEdit window showing what the `texteditor`
// reference shows, for otorongo-refcheck's live scenes (PHASE5 T4). A
// development tool, not part of the product.
//
//   oto-texteditscene --scene reference

import AppKit
import Foundation
import TextEditCore

@MainActor final class Scene: NSObject, NSApplicationDelegate {
    let name: String
    private var document: TextEditDocument?
    init(_ name: String) { self.name = name }

    func applicationDidFinishLaunching(_ notification: Notification) {
        guard name == "reference" else {
            FileHandle.standardError.write(Data("oto-texteditscene: no scene \(name)\n".utf8))
            exit(2)
        }
        let doc = TextEditDocument(rich: true)
        NSDocumentController.shared.addDocument(doc)
        doc.makeWindowControllers()
        document = doc
        // The reference's window: its top left, 14 points in (the shadow), under no menu bar.
        doc.windowController?.window?.setFrameOrigin(NSPoint(x: 14, y: 0))
        doc.windowController?.showWindow(nil)
        doc.windowController?.textView.insertText("This is a text editor test.", replacementRange: NSRange(location: NSNotFound, length: 0))
    }
}

let arguments = CommandLine.arguments
guard arguments.count == 3, arguments[1] == "--scene" else {
    FileHandle.standardError.write(Data("usage: oto-texteditscene --scene NAME\n".utf8))
    exit(2)
}
MainActor.assumeIsolated {
    let scene = Scene(arguments[2])
    NSApplication.shared.delegate = scene
    withExtendedLifetime(scene) { NSApplication.shared.run() }
}
