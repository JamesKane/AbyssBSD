// SPDX-License-Identifier: BSD-2-Clause
//
// A Preview document: one picture, read from a file's bytes, never written.
// The format is told by the first bytes (NSImage does that), not by the name.

@_spi(Otorongo) import AppKit
import Foundation

@MainActor
@Responder
public final class PreviewDocument: NSDocument {
    public static let types = [("public.png", ["png"]), ("public.jpeg", ["jpg", "jpeg"]),
                               ("com.compuserve.gif", ["gif"]), ("public.tiff", ["tif", "tiff"])]
    public private(set) var image: NSImage?

    public override class var writableTypes: [String] { [] }

    public override func read(from data: Data, ofType typeName: String) throws {
        guard let image = NSImage(data: data) else { throw CocoaError(.fileReadCorruptFile) }
        self.image = image
        for c in windowControllers { (c as? PreviewWindowController)?.imageChanged() }
    }

    public override func makeWindowControllers() { addWindowController(PreviewWindowController(document: self)) }
}
