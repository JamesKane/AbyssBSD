// SPDX-License-Identifier: BSD-2-Clause
//
// Preview without a screen: the layout's arithmetic, a document read from
// bytes (the format told by the first bytes, not the name), and the window's
// zoom and turns.

import Foundation
import Testing
@_spi(Otorongo) import AppKit
@_spi(Otorongo) @testable import PreviewCore

/// An 8 x 6 GIF.
private let gif = Data(base64Encoded: "R0lGODlhCAAGAPUAAAAAACAAFAAoFCAoKEAAKGAAPEAoPABQKCBQPAB4PGAoUCB4UEBQUGBQZEB4ZGB4eIAAUKAAZIAoZKAoeMAAeIBQeACgUCCgZECgeADIZCDIeOAAjMAojOAooKBQjIB4jKB4oMBQoOBQtMB4tOB4yGCgjEDIjGDIoICgoKCgtIDItMCgyOCg3KDIyMDI3ODI8AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAACH5BAAAAAAALAAAAAAIAAYAAAYsQECAUIBEKBvBwKCQTDidA4LRqHhCosTC8fiARiTLBVNCpVasjMZ0UrVcryAAOw==")!

@Suite struct LayoutTests {
    @Test func turnsSwapTheSidesAndWrap() {
        var l = PreviewLayout(imageSize: CGSize(width: 8, height: 6))
        #expect(l.turnedSize == CGSize(width: 8, height: 6))
        l.rotate(clockwise: true)
        #expect(l.turnedSize == CGSize(width: 6, height: 8) && l.quarterTurns == 1)
        l.rotate(clockwise: false); l.rotate(clockwise: false)
        #expect(l.quarterTurns == 3)
        l.rotate(clockwise: true)
        #expect(l.quarterTurns == 0)
    }

    @Test func zoomStepsThroughTheTableBothWays() {
        var l = PreviewLayout(imageSize: CGSize(width: 100, height: 50))
        l.zoomIn(); #expect(l.zoom == 1.5)
        l.zoomOut(); l.zoomOut(); #expect(l.zoom == 0.75)
        for _ in 0..<40 { l.zoomIn() }
        #expect(l.zoom == 16)
        for _ in 0..<40 { l.zoomOut() }
        #expect(l.zoom == 0.05)
        l.actualSize(); #expect(l.zoom == 1)
        #expect(l.displaySize == CGSize(width: 100, height: 50))
    }

    @Test func fitShrinksButNeverEnlarges() {
        #expect(PreviewLayout.fit(CGSize(width: 2000, height: 500), in: CGSize(width: 1000, height: 1000)) == 0.5)
        #expect(PreviewLayout.fit(CGSize(width: 100, height: 100), in: CGSize(width: 1000, height: 1000)) == 1)
        #expect(PreviewLayout.fit(.zero, in: CGSize(width: 10, height: 10)) == 1)
        var l = PreviewLayout(imageSize: CGSize(width: 400, height: 100))
        l.rotate(clockwise: true)           // 100 wide, 400 tall as it sits
        l.zoomToFit(in: CGSize(width: 200, height: 200))
        #expect(l.zoom == 0.5)
    }

    @Test func theFrameIsCentredOnWholePixels() {
        var l = PreviewLayout(imageSize: CGSize(width: 9, height: 5))
        #expect(l.frame(in: CGSize(width: 20, height: 11)) == CGRect(x: 5, y: 3, width: 9, height: 5))
        l.zoom = 2
        #expect(l.caption == "9 \u{00D7} 5 pixels, 200%")
    }
}

@MainActor private func setUp() -> NSDocumentController {
    let app = NSApplication.shared
    app._backend = OffscreenBackendProvider()
    return NSDocumentController()
}

@MainActor @Suite struct DocumentTests {
    @Test func aPictureIsReadWhateverItsTypeNameSays() throws {
        _ = setUp()
        let doc = PreviewDocument()
        try doc.read(from: gif, ofType: "public.png")      // told by its bytes
        #expect(doc.image?.size == NSSize(width: 8, height: 6))
    }

    @Test func somethingThatIsNotAPictureIsRefused() {
        _ = setUp()
        let doc = PreviewDocument()
        #expect(throws: (any Error).self) { try doc.read(from: Data("not a picture".utf8), ofType: "public.png") }
        #expect(doc.image == nil)
        #expect(PreviewDocument.writableTypes.isEmpty)
    }

    @Test func theWindowShowsItAndZoomsAndTurns() throws {
        _ = setUp()
        let doc = PreviewDocument()
        try doc.read(from: gif, ofType: "public.gif")
        let c = PreviewWindowController(document: doc)
        #expect(c.layout.zoom == 1)
        #expect(c.window?.contentLayoutRect.size.width ?? 0 >= PreviewWindowController.smallestContent.width)
        c.zoomIn(nil)
        #expect(c.layout.zoom == 1.5)
        c.rotateRight(nil)
        #expect(c.layout.quarterTurns == 1 && c.layout.displaySize == CGSize(width: 9, height: 12))
        c.actualSize(nil); c.rotateLeft(nil)
        #expect(c.layout.quarterTurns == 0 && c.layout.zoom == 1)
    }

    /// The View menu's items have no target: the responder chain finds the
    /// window's controller only by its action table.
    @Test func theMenusActionsReachTheController() throws {
        _ = setUp()
        let doc = PreviewDocument()
        try doc.read(from: gif, ofType: "public.gif")
        let c = PreviewWindowController(document: doc)
        for action in ["zoomIn:", "zoomOut:", "actualSize:", "zoomToFit:", "rotateLeft:", "rotateRight:"] {
            #expect(c.responds(to: Selector(action)), "\(action)")
        }
        #expect(NSApplication.shared.sendAction(Selector("zoomIn:"), to: c, from: nil))
        #expect(c.layout.zoom == 1.5)
    }

    @Test func aBigPictureOpensFitted() {
        var l = PreviewLayout(imageSize: CGSize(width: 3600, height: 1280))
        l.zoom = PreviewLayout.fit(l.imageSize, in: PreviewWindowController.largestInitialContent)
        #expect(l.displaySize.width <= 900 && l.displaySize.height <= 640)
    }
}

@MainActor @Suite struct DrawingTests {
    /// The first pixel of the GIF is (0, 0, 0) at the top left, and its last
    /// at the bottom right is not: a quarter turn clockwise moves the top
    /// left corner to the top right.
    @Test func aTurnClockwiseMovesTheTopLeftToTheTopRight() throws {
        _ = setUp()
        let doc = PreviewDocument()
        try doc.read(from: gif, ofType: "public.gif")
        let view = PreviewImageView(frame: NSRect(x: 0, y: 0, width: 6, height: 8))
        view.image = doc.image
        var l = PreviewLayout(imageSize: doc.image!.size)
        l.rotate(clockwise: true)
        view.layout = l
        let canvas = NSImage(size: NSSize(width: 6, height: 8))
        canvas.lockFocus(); view.draw(view.bounds); canvas.unlockFocus()
        let out = try #require(canvas.rasterized())
        let px = [UInt8](out.dataProvider!.data!)
        let stride = out.bytesPerRow
        func rgb(_ x: Int, _ y: Int) -> [UInt8] { let o = y * stride + x * 4; return [px[o], px[o + 1], px[o + 2]] }
        let upright = try #require(NSImage(data: gif)?.rasterized())
        let up = [UInt8](upright.dataProvider!.data!)
        let ustride = upright.bytesPerRow
        // (The canvas's rows run bottom up, so the picture's top is row 7.)
        // Unturned top-left (0, 0) is turned to the top-right (5, 0); unturned bottom-left (0, 5) to the top-left (0, 0).
        #expect(rgb(5, 7) == [up[0], up[1], up[2]])
        #expect(rgb(0, 7) == [up[5 * ustride], up[5 * ustride + 1], up[5 * ustride + 2]])
    }
}
