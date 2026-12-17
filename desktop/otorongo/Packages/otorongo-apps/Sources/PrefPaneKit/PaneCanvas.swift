// SPDX-License-Identifier: BSD-2-Clause
//
// A pane's view, laid out in the reference's own pixels: the origin is the
// top left of the pane (the window's content below the toolbar), and
// `place` takes a rectangle as the reference image shows it, so a pane
// reads against its picture. The reference's window starts 14 px in (the
// shadow) and its content 79 px down (title bar 23 and toolbar 56).

@_spi(Otorongo) import AppKit
import Foundation

@MainActor
open class PaneCanvas: NSView {
    public static let imageOriginX: CGFloat = 14
    public static let imageOriginY: CGFloat = 79

    open override var isFlipped: Bool { true }
    /// Where the pane's own coordinates start, in the reference's image.
    public var origin = NSPoint(x: PaneCanvas.imageOriginX, y: PaneCanvas.imageOriginY)

    public init(width: CGFloat = 595, height: CGFloat) {
        super.init(frame: NSRect(x: 0, y: 0, width: width, height: height))
    }
    public required init?(coder: NSCoder) { nil }

    /// `r` (x, y, width, height in the reference's pixels) in the pane's coordinates.
    public func local(_ r: [CGFloat]) -> NSRect {
        NSRect(x: r[0] - origin.x, y: r[1] - origin.y, width: r[2], height: r[3])
    }

    @discardableResult
    public func place<V: NSView>(_ v: V, _ r: [CGFloat]) -> V {
        v.frame = local(r)
        addSubview(v)
        return v
    }

    @discardableResult
    public func label(_ s: String, _ r: [CGFloat], size: CGFloat = 13, alignment: NSTextAlignment = .left) -> NSTextField {
        let t = NSTextField(labelWithString: s)
        t.font = NSFont.systemFont(ofSize: size)
        t.alignment = alignment
        return place(t, r)
    }

    @discardableResult
    public func separator(_ r: [CGFloat]) -> NSBox {
        let b = NSBox(frame: .zero)
        b.boxType = .separator
        return place(b, r)
    }

    @discardableResult
    public func popUp(_ titles: [String], selected: Int = 0, _ r: [CGFloat]) -> NSPopUpButton {
        let p = NSPopUpButton(frame: .zero, pullsDown: false)
        p.addItems(withTitles: titles)
        p.selectItem(at: selected)
        return place(p, r)
    }

    @discardableResult
    public func radio(_ title: String, on: Bool, _ r: [CGFloat], target: AnyObject?, action: Selector?) -> NSButton {
        let b = NSButton(radioButtonWithTitle: title, target: target, action: action)
        b.state = on ? .on : .off
        return place(b, r)
    }

    @discardableResult
    public func checkbox(_ title: String, on: Bool, _ r: [CGFloat], target: AnyObject?, action: Selector?) -> NSButton {
        let b = NSButton(checkboxWithTitle: title, target: target, action: action)
        b.state = on ? .on : .off
        return place(b, r)
    }
}

/// Radio buttons that exclude one another, which Cocoa does with an `NSMatrix`
/// (not built): choosing one clears the rest and reports its index.
@MainActor
public final class RadioGroup {
    public private(set) var buttons: [NSButton] = []
    public var onChange: (Int) -> Void = { _ in }

    public init() {}

    public func add(_ b: NSButton) { buttons.append(b) }

    public var selectedIndex: Int {
        get { buttons.firstIndex { $0.state == .on } ?? -1 }
        set { for (i, b) in buttons.enumerated() { b.state = i == newValue ? .on : .off } }
    }

    /// Call from each button's action.
    public func choose(_ sender: Any?) {
        guard let b = sender as? NSButton, let i = buttons.firstIndex(where: { $0 === b }) else { return }
        selectedIndex = i
        onChange(i)
    }
}
