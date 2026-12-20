// SPDX-License-Identifier: BSD-2-Clause
//
// The picture window: the picture in a scroll view, centred when it is
// smaller than the window. Zoom and the quarter turns act on the picture's
// layout; the window follows only when a picture is first shown.

@_spi(Otorongo) import AppKit
import Foundation

/// The picture, drawn turned and scaled into the middle of the view.
@MainActor
final class PreviewImageView: NSView {
    var image: NSImage?
    var layout = PreviewLayout(imageSize: .zero) { didSet { needsDisplay = true } }
    override var isFlipped: Bool { true }

    override func draw(_ dirtyRect: NSRect) {
        guard let image, let c = NSGraphicsContext.current?.cgContext else { return }
        let target = layout.frame(in: bounds.size)
        c.saveGState()
        c.translateBy(x: target.midX, y: target.midY)
        c.rotate(by: CGFloat(layout.quarterTurns) * .pi / 2)
        c.scaleBy(x: layout.zoom, y: layout.zoom)
        let s = layout.imageSize
        image._draw(upright: NSRect(x: -s.width / 2, y: -s.height / 2, width: s.width, height: s.height), flipped: true)
        c.restoreGState()
    }
}

@MainActor
@Responder
public final class PreviewWindowController: NSWindowController {
    /// The largest a picture's window opens: a picture bigger than this is fitted.
    public static let largestInitialContent = NSSize(width: 900, height: 640)
    public static let smallestContent = NSSize(width: 160, height: 100)

    let scrollView = NSScrollView(frame: .zero)
    let pictureView = PreviewImageView(frame: .zero)
    public private(set) var layout = PreviewLayout(imageSize: .zero)

    public init(document: PreviewDocument) {
        let style: NSWindow.StyleMask = [.titled, .closable, .miniaturizable, .resizable]
        let window = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 400, height: 300), styleMask: style,
                              backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        scrollView.hasVerticalScroller = true
        scrollView.hasHorizontalScroller = true
        scrollView.autohidesScrollers = true
        scrollView.borderType = .noBorder
        scrollView.autoresizingMask = [.width, .height]
        scrollView.drawsBackground = true
        scrollView.backgroundColor = NSColor(calibratedWhite: 0.5, alpha: 1)
        scrollView.documentView = pictureView
        window.contentView = scrollView
        super.init(window: window)
        shouldCascadeWindows = true
        window.delegate = self
        self.document = document
        imageChanged()
        window.center()
    }

    public required init?(coder: NSCoder) { fatalError("a window controller is not coded") }

    /// A picture was read (or read again): show it fitted to the largest first window.
    public func imageChanged() {
        guard let image = (document as? PreviewDocument)?.image else { return }
        pictureView.image = image
        layout = PreviewLayout(imageSize: image.size)
        layout.zoom = PreviewLayout.fit(image.size, in: Self.largestInitialContent)
        let d = layout.displaySize
        let content = NSSize(width: max(d.width, Self.smallestContent.width), height: max(d.height, Self.smallestContent.height))
        if let window { window.setContentSize(content) }
        applyLayout()
    }

    private func applyLayout() {
        let clip = scrollView.contentSize
        let d = layout.displaySize
        pictureView.frame = NSRect(x: 0, y: 0, width: max(d.width, clip.width), height: max(d.height, clip.height))
        pictureView.layout = layout
        window?.title = document?.displayName ?? "Preview"
    }

    public func windowDidResize(_ notification: Notification) { applyLayout() }

    // MARK: View and Tools menu actions

    @IBAction public func zoomIn(_ sender: Any?) { layout.zoomIn(); applyLayout() }
    @IBAction public func zoomOut(_ sender: Any?) { layout.zoomOut(); applyLayout() }
    @IBAction public func actualSize(_ sender: Any?) { layout.actualSize(); applyLayout() }
    @IBAction public func zoomToFit(_ sender: Any?) { layout.zoomToFit(in: scrollView.contentSize); applyLayout() }
    @IBAction public func rotateLeft(_ sender: Any?) { layout.rotate(clockwise: false); applyLayout() }
    @IBAction public func rotateRight(_ sender: Any?) { layout.rotate(clockwise: true); applyLayout() }
}
