// SPDX-License-Identifier: BSD-2-Clause
//
// NSDrawer (PHASE5 T3): a panel that slides out from the side of its parent
// window. It is the sheet's mechanism at a side: under Wayland the
// WindowServer keeps it attached (`otorongo-window-v1`, edge left or right);
// without that AppKit places it by hints. There is no slide animation, and
// its look is `drawer.frame`, checked against mail-1 (`refcheck/appkit-sheets.md`).

public import Foundation

public enum NSDrawerState: Int, Sendable {
    case closed, closing, open, opening
}

@MainActor
public protocol NSDrawerDelegate: AnyObject {
    func drawerShouldClose(_ sender: NSDrawer) -> Bool
    func drawerShouldOpen(_ sender: NSDrawer) -> Bool
}

@MainActor extension NSDrawerDelegate {
    public func drawerShouldClose(_ sender: NSDrawer) -> Bool { true }
    public func drawerShouldOpen(_ sender: NSDrawer) -> Bool { true }
}

@Responder
@MainActor
open class NSDrawer: NSResponder {
    public static let willOpenNotification = Notification.Name("NSDrawerWillOpenNotification")
    public static let didOpenNotification = Notification.Name("NSDrawerDidOpenNotification")
    public static let willCloseNotification = Notification.Name("NSDrawerWillCloseNotification")
    public static let didCloseNotification = Notification.Name("NSDrawerDidCloseNotification")

    open weak var delegate: (any NSDrawerDelegate)?
    open private(set) var state: NSDrawerState = .closed
    /// The side it hangs from: left or right (a drawer on the top or bottom is not made).
    open var preferredEdge: NSRectEdge
    /// The panel the drawer's content lives in.
    private let panel: NSPanel

    open weak var parentWindow: NSWindow? {
        didSet {
            oldValue?._drawers.removeAll { $0 === self }
            if let p = parentWindow, !p._drawers.contains(where: { $0 === self }) { p._drawers.append(self) }
        }
    }

    /// What the panel adds round the content (mail-1): 7 above, 4 below, 5 at the outer side, none at
    /// the parent's (the panel's body runs under it).
    static let rim = NSSize(width: 5, height: 11)

    private var body: NSView { panel.contentView! }
    private var content: NSView?
    private var rightEdge: Bool { edge == .maxX }

    private func innerRect(_ size: NSSize) -> NSRect {
        NSRect(x: rightEdge ? 0 : Self.rim.width, y: 4, width: max(0, size.width - Self.rim.width), height: max(0, size.height - 11))
    }

    open var contentView: NSView? {
        get { content }
        set {
            content?.removeFromSuperview()
            content = newValue
            if let v = newValue {
                v.frame = innerRect(body.frame.size)
                v.autoresizingMask = [.width, .height]
                body.addSubview(v)
            }
        }
    }

    open var contentSize: NSSize {
        get { innerRect(panel.contentRect(forFrameRect: panel.frame).size).size }
        set { panel.setContentSize(NSSize(width: newValue.width + Self.rim.width, height: newValue.height + Self.rim.height)); _reposition() }
    }
    /// How far from the parent's top (and bottom) the drawer starts (and stops short).
    open var leadingOffset: CGFloat = 0 { didSet { _reposition() } }
    open var trailingOffset: CGFloat = 0 { didSet { _reposition() } }

    public init(contentSize: NSSize, preferredEdge edge: NSRectEdge) {
        preferredEdge = edge
        panel = NSPanel(contentRect: NSRect(x: 0, y: 0, width: contentSize.width + Self.rim.width,
                                            height: contentSize.height + Self.rim.height),
                        styleMask: [], backing: .buffered, defer: false)
        panel.isReleasedWhenClosed = false
        panel._drawerFrame = true
        super.init()
        self.contentView = NSView(frame: .zero)
    }

    private var edge: NSRectEdge { preferredEdge == .minX ? .minX : .maxX }

    // MARK: Opening and closing

    open func open() { open(on: edge) }
    open func open(on edge: NSRectEdge) {
        guard state == .closed || state == .closing, let parent = parentWindow, parent.isVisible else { return }
        if delegate?.drawerShouldOpen(self) == false { return }
        NotificationCenter.default.post(name: Self.willOpenNotification, object: self)
        preferredEdge = edge
        state = .opening
        panel._attachEdge = edge == .minX ? 2 : 3
        panel._attachLeading = leadingOffset
        content?.frame = innerRect(body.frame.size)
        panel.contentView?.needsDisplay = true
        panel.sheetParent = parent
        if let b = panel._backend, let p = parent._backend { _ = b.attachAsSheet(to: p) }
        _reposition()
        panel.orderFront(nil)
        state = .open
        NotificationCenter.default.post(name: Self.didOpenNotification, object: self)
    }

    open func close() {
        guard state == .open || state == .opening else { return }
        if delegate?.drawerShouldClose(self) == false { return }
        NotificationCenter.default.post(name: Self.willCloseNotification, object: self)
        state = .closing
        panel._backend?.detachSheet()
        panel.orderOut(nil)
        panel.sheetParent = nil
        state = .closed
        NotificationCenter.default.post(name: Self.didCloseNotification, object: self)
    }

    @IBAction open func toggle(_ sender: Any?) {
        if state == .open || state == .opening { close() } else { open() }
    }
    @IBAction open func open(_ sender: Any?) { open() }
    @IBAction open func close(_ sender: Any?) { close() }

    /// Where the drawer goes: at the side of the parent, from below its title bar.
    func _reposition() {
        guard let parent = parentWindow, panel.sheetParent != nil else { return }
        let size = panel.frame.size
        let x = edge == .minX ? parent.frame.minX - size.width : parent.frame.maxX
        let top = parent.frame.maxY - parent._sheetOffset - leadingOffset
        panel.setFrameOrigin(NSPoint(x: x.rounded(), y: (top - size.height).rounded()))
    }
}
