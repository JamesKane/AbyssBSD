// SPDX-License-Identifier: BSD-2-Clause
//
// The document window: a text view in a scroll view with a ruler above it,
// as Jaguar's TextEdit has it. The reference (`texteditor`) window is 475
// by 473 with its title bar, inside a 503 by 496 picture that has the shadow.

@_spi(Otorongo) import AppKit
import Foundation

@MainActor
public final class TextEditWindowController: NSWindowController {
    public let textView: NSTextView
    public let scrollView: NSScrollView

    public init(document: TextEditDocument) {
        let style: NSWindow.StyleMask = [.titled, .closable, .miniaturizable, .resizable]
        let content = NSWindow.contentRect(forFrameRect: NSRect(x: 0, y: 0, width: 475, height: 473), styleMask: style)
        let window = NSWindow(contentRect: content, styleMask: style, backing: .buffered, defer: false)
        let scroll = NSScrollView(frame: content)
        scroll.hasVerticalScroller = true
        scroll.leavesRoomForGrowBox = true
        scroll.autoresizingMask = [.width, .height]
        scroll.borderType = .noBorder
        let size = scroll.contentSize
        let layout = NSLayoutManager()
        let container = NSTextContainer(size: NSSize(width: size.width, height: NSTextContainer.unboundedSize))
        container.widthTracksTextView = true
        layout.addTextContainer(container)
        document.textStorage.addLayoutManager(layout)
        let view = NSTextView(frame: NSRect(origin: .zero, size: size), textContainer: container)
        view.autoresizingMask = [.width]
        view.isVerticallyResizable = true
        view.minSize = .zero          // as tall as the clip view, which the ruler takes room from
        view.allowsUndo = true
        view.isSelectable = true
        view.isEditable = true
        scroll.documentView = view
        let ruler = NSRulerView(scrollView: scroll, orientation: .horizontal)
        ruler.clientView = view
        ruler.reservedThicknessForAccessoryView = TextEditRulerAccessory.height
        ruler.accessoryView = TextEditRulerAccessory(textView: view)
        scroll.horizontalRulerView = ruler
        scroll.hasHorizontalRuler = true
        scroll.rulersVisible = document.isRichText
        window.contentView = scroll
        textView = view
        scrollView = scroll
        super.init(window: window)
        shouldCascadeWindows = true
        view.isRichText = document.isRichText
        view.typingAttributes = TextEditDocument.defaultAttributes(rich: document.isRichText)
        window.initialFirstResponder = view
        window.center()
    }

    public required init?(coder: NSCoder) { fatalError("a window controller is not coded") }

    /// The document became rich or plain, or was read as the other.
    public func documentTypeChanged() {
        guard let doc = document as? TextEditDocument else { return }
        textView.isRichText = doc.isRichText
        scrollView.rulersVisible = doc.isRichText
        textView.typingAttributes = TextEditDocument.defaultAttributes(rich: doc.isRichText)
        synchronizeWindowTitleWithDocumentName()
    }

    public override func showWindow(_ sender: Any?) {
        super.showWindow(sender)
        _ = window?.makeFirstResponder(textView)
    }
}
