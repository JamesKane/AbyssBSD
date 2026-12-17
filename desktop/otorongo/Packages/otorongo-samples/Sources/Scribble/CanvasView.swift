// SPDX-License-Identifier: BSD-2-Clause
//
// The drawing surface: CoreGraphics drawing in `draw(_:)`, the mouse
// (press, drag, release, and hovering for the position read-out), and a drop
// target for pictures and colour text. Public AppKit only; the same source
// on both SDKs (the one difference, NSColor's components, is in Drawing.swift).

import AppKit
#if canImport(OtorongoActions)
import OtorongoActions
#endif

@MainActor
final class CanvasView: NSView {
    private(set) var drawing = Drawing()
    var tool = ShapeKind.freehand
    var color = RGB.black
    var lineWidth = 3.0
    private(set) var backgroundImage: NSImage?
    /// Told where the pointer is (nil: it left), and what the drop did.
    var onPointer: ((CGPoint?) -> Void)?
    var onDropColor: ((RGB) -> Void)?

    private var current: Stroke?

    override init(frame frameRect: NSRect) {
        super.init(frame: frameRect)
        registerForDraggedTypes([.fileURL, .string])
    }

    @available(*, unavailable) required init?(coder: NSCoder) { fatalError("no nib") }

    /// Top-left origin, so a stroke's points are what the person sees.
    override var isFlipped: Bool { true }
    override var acceptsFirstResponder: Bool { true }

    // MARK: Drawing

    override func draw(_ dirtyRect: NSRect) {
        guard let c = NSGraphicsContext.current?.cgContext else { return }
        c.setFillColor(red: 1, green: 1, blue: 1, alpha: 1)
        c.fill(bounds)
        if let image = backgroundImage {
            image.draw(in: bounds, from: .zero, operation: .sourceOver, fraction: 1)
        }
        for stroke in drawing.strokes + (current.map { [$0] } ?? []) { Self.paint(stroke, in: c) }
    }

    static func paint(_ s: Stroke, in c: CGContext) {
        guard s.isVisible else { return }
        c.saveGState()
        defer { c.restoreGState() }
        c.setStrokeColor(red: CGFloat(s.color.red), green: CGFloat(s.color.green), blue: CGFloat(s.color.blue), alpha: 1)
        c.setFillColor(red: CGFloat(s.color.red), green: CGFloat(s.color.green), blue: CGFloat(s.color.blue), alpha: 1)
        c.setLineWidth(CGFloat(s.width))
        c.setLineCap(.round)
        c.setLineJoin(.round)
        switch s.kind {
        case .freehand:
            if s.points.count == 1, let p = s.points.first {
                let r = CGFloat(s.width) / 2
                c.fillEllipse(in: CGRect(x: p.x - r, y: p.y - r, width: 2 * r, height: 2 * r))
            } else {
                c.beginPath()
                c.move(to: s.points[0])
                for p in s.points.dropFirst() { c.addLine(to: p) }
                c.strokePath()
            }
        case .line:
            c.beginPath()
            c.move(to: s.points[0])
            c.addLine(to: s.points[s.points.count - 1])
            c.strokePath()
        case .rectangle:
            c.stroke(s.box)
        case .oval:
            c.strokeEllipse(in: s.box)
        }
    }

    // MARK: The mouse

    private func point(_ event: NSEvent) -> CGPoint { convert(event.locationInWindow, from: nil) }

    override func mouseDown(with event: NSEvent) {
        // Apple declares NSView.window unowned(unsafe), so a Mac build needs the marker.
        _ = unsafe window?.makeFirstResponder(self)
        current = Stroke(kind: tool, color: color, width: lineWidth, points: [point(event)])
        if tool != .freehand { current?.points.append(point(event)) }
        needsDisplay = true
    }

    override func mouseDragged(with event: NSEvent) {
        guard current != nil else { return }
        current?.extend(to: point(event))
        needsDisplay = true
        onPointer?(point(event))
    }

    override func mouseUp(with event: NSEvent) {
        guard var stroke = current else { return }
        current = nil
        stroke.extend(to: point(event))
        if stroke.isVisible { add(stroke) }
        needsDisplay = true
    }

    /// Hover: the read-out follows the pointer. (The window must accept
    /// mouse-moved events; Apple has no mouse-exited without a tracking area,
    /// which Otorongo's AppKit does not have, so the read-out simply keeps
    /// the last position.)
    override func mouseMoved(with event: NSEvent) { onPointer?(point(event)) }

    // MARK: Changes, each undoable

    func add(_ stroke: Stroke) {
        drawing.strokes.append(stroke)
        undoManager?.registerUndo(withTarget: self) { view in MainActor.assumeIsolated { view.removeLast() } }
        undoManager?.setActionName("Draw \(stroke.kind.title)")
        needsDisplay = true
        trace("stroke \(stroke.kind.title) \(stroke.points.count) points, \(drawing.strokes.count) shapes")
    }

    private func removeLast() {
        guard let stroke = drawing.strokes.popLast() else { return }
        undoManager?.registerUndo(withTarget: self) { view in MainActor.assumeIsolated { view.add(stroke) } }
        undoManager?.setActionName("Draw \(stroke.kind.title)")
        needsDisplay = true
        trace("removed last, \(drawing.strokes.count) shapes")
    }

    func clear() {
        let old = drawing.strokes
        guard !old.isEmpty else { return }
        drawing.strokes = []
        undoManager?.registerUndo(withTarget: self) { view in MainActor.assumeIsolated { view.restore(old) } }
        undoManager?.setActionName("Clear")
        needsDisplay = true
        trace("clear")
    }

    private func restore(_ strokes: [Stroke]) {
        drawing.strokes = strokes
        undoManager?.registerUndo(withTarget: self) { view in MainActor.assumeIsolated { view.clear() } }
        undoManager?.setActionName("Clear")
        needsDisplay = true
    }

    // MARK: Dropping

    /// What a drag could do, from what it carries.
    func dragOperation(for pasteboard: NSPasteboard) -> NSDragOperation {
        action(for: pasteboard) == nil ? [] : .copy
    }

    func performDrop(from pasteboard: NSPasteboard) -> Bool {
        guard let action = action(for: pasteboard) else { return false }
        switch action {
        case .setColor(let c):
            color = c
            onDropColor?(c)
            trace("drop colour \(c.hex)")
        case .setBackground(let url):
            guard let image = NSImage(contentsOf: url) else { trace("drop unreadable \(url.lastPathComponent)"); return false }
            backgroundImage = image
            needsDisplay = true
            trace("drop picture \(url.lastPathComponent)")
        }
        return true
    }

    private func action(for pasteboard: NSPasteboard) -> DropAction? {
        let urls = pasteboard.readObjects(forClasses: [NSURL.self], options: [.urlReadingFileURLsOnly: true]) as? [URL] ?? []
        let strings = pasteboard.string(forType: .string).map { [$0] } ?? []
        return DropAction.interpret(fileURLs: urls, strings: strings)
    }

    // MARK: The drag destination
    // `NSView` adopts `NSDraggingDestination` in both SDKs, so these are
    // plain overrides (a Mac build of the first draft, without `override`, was
    // refused: "overriding declaration requires an 'override' keyword").

    override func draggingEntered(_ sender: any NSDraggingInfo) -> NSDragOperation {
        dragOperation(for: sender.draggingPasteboard)
    }
    override func performDragOperation(_ sender: any NSDraggingInfo) -> Bool {
        performDrop(from: sender.draggingPasteboard)
    }
}
