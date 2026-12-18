// SPDX-License-Identifier: BSD-2-Clause

import Testing
@testable @_spi(Otorongo) import AppKit

final class FlippedView: NSView {
    override var isFlipped: Bool { true }
}

@MainActor @Suite(.serialized) struct ViewTests {
    @Test func assigningSubviewsAddsRemovesAndReorders() {
        _ = freshApp()
        let w = window()
        let parent = NSView(frame: NSRect(x: 0, y: 0, width: 100, height: 100))
        w.contentView!.addSubview(parent)
        let a = Probe("a", .zero, focusable: true), b = Probe("b", .zero), c = Probe("c", .zero)
        let elsewhere = NSView(frame: .zero)
        elsewhere.addSubview(c)
        parent.subviews = [a, b]
        #expect(a.superview === parent && a.window === w && a.nextResponder === parent)
        #expect(w.makeFirstResponder(a))
        // Reordered, not taken out: the focus stays.
        parent.subviews = [b, a]
        #expect(parent.subviews == [b, a] && w.firstResponder === a)
        parent.subviews = [c, b, c]
        #expect(parent.subviews == [c, b] && elsewhere.subviews.isEmpty && c.superview === parent)
        #expect(a.superview == nil && a.window == nil && a.nextResponder == nil && w.firstResponder === w)
        parent.subviews = []
        #expect(b.superview == nil && c.window == nil && parent.subviews.isEmpty)
    }

    @Test func coordinatesConvertThroughFlippedAndUnflippedViews() {
        _ = freshApp()
        let w = window(NSSize(width: 200, height: 100))
        let flipped = FlippedView(frame: NSRect(x: 20, y: 10, width: 100, height: 60))
        let child = NSView(frame: NSRect(x: 5, y: 5, width: 20, height: 20))
        w.contentView!.addSubview(flipped)
        flipped.addSubview(child)
        // The flipped view's (0, 0) is its top-left: window (20, 70).
        #expect(flipped.convert(NSPoint(x: 0, y: 0), to: nil) == NSPoint(x: 20, y: 70))
        // The child sits 5 down from the flipped view's top; its own (0, 0)
        // (bottom-left, unflipped) is 25 down: window (25, 45).
        #expect(child.convert(NSPoint(x: 0, y: 0), to: nil) == NSPoint(x: 25, y: 45))
        #expect(child.convert(NSPoint(x: 25, y: 45), from: nil) == NSPoint(x: 0, y: 0))
        let r = child.convert(child.bounds, to: nil)
        #expect(r == NSRect(x: 25, y: 45, width: 20, height: 20))
    }

    @Test func hitTestingFindsTheDeepestVisibleView() {
        _ = freshApp()
        let w = window()
        let a = Probe("a", NSRect(x: 0, y: 0, width: 200, height: 150))
        let b = Probe("b", NSRect(x: 50, y: 50, width: 50, height: 50))
        let c = Probe("c", NSRect(x: 60, y: 60, width: 50, height: 50))
        w.contentView!.addSubview(a)
        a.addSubview(b)
        a.addSubview(c)               // above b, overlapping it
        #expect(w.contentView!.hitTest(NSPoint(x: 70, y: 70)) === c)
        #expect(w.contentView!.hitTest(NSPoint(x: 55, y: 55)) === b)
        #expect(w.contentView!.hitTest(NSPoint(x: 10, y: 10)) === a)
        c.isHidden = true
        #expect(w.contentView!.hitTest(NSPoint(x: 70, y: 70)) === b)
        #expect(w.contentView!.hitTest(NSPoint(x: 250, y: 10)) === w.contentView)
    }

    @Test func mouseEventsGoToTheViewUnderThePointerThenFollowIt() {
        _ = freshApp()
        let w = window()
        let p = Probe("p", NSRect(x: 10, y: 10, width: 50, height: 50))
        w.contentView!.addSubview(p)
        w.makeKeyAndOrderFront(nil)
        click(NSPoint(x: 20, y: 30), in: w)
        #expect(p.log == ["down p \(NSPoint(x: 10, y: 20))", "up p"])
    }

    @Test func theClickThatActivatesAWindowStopsThereUnlessTheViewTakesFirstMouse() {
        _ = freshApp()
        let w1 = window(), w2 = window()
        let p = Probe("p", NSRect(x: 10, y: 10, width: 50, height: 50))
        w1.contentView!.addSubview(p)
        w1.orderFront(nil)
        w2.makeKeyAndOrderFront(nil)
        click(NSPoint(x: 20, y: 20), in: w1)
        #expect(w1.isKeyWindow && !w2.isKeyWindow)
        #expect(p.log.isEmpty)
        w2.makeKeyAndOrderFront(nil)
        p.firstMouse = true
        click(NSPoint(x: 20, y: 20), in: w1)
        #expect(p.log.count == 2)
    }

    @Test func keysPassUpTheResponderChainToTheWindow() {
        let provider = freshApp()
        let w = window()
        let outer = Probe("outer", NSRect(x: 0, y: 0, width: 300, height: 200))
        let inner = Probe("inner", NSRect(x: 10, y: 10, width: 50, height: 50), focusable: true)
        w.contentView!.addSubview(outer)
        outer.addSubview(inner)
        w.makeKeyAndOrderFront(nil)
        _ = w.makeFirstResponder(inner)
        NSApp.sendEvent(key("q", in: w))
        #expect(inner.log == ["key inner"] && outer.log == ["key outer"])
        #expect(provider.beeps == 1)               // nobody took it: the window beeps
        #expect(inner.nextResponder === outer && outer.nextResponder === w.contentView
                && w.contentView?.nextResponder === w)
    }

    /// Springs and struts: the change is shared among an axis's flexible
    /// parts in proportion to their sizes.
    @Test func autoresizingSharesTheChangeAmongFlexibleParts() {
        let parent = NSView(frame: NSRect(x: 0, y: 0, width: 100, height: 100))
        let a = NSView(frame: NSRect(x: 10, y: 10, width: 30, height: 30))
        a.autoresizingMask = [.width, .maxYMargin]
        let b = NSView(frame: NSRect(x: 10, y: 20, width: 30, height: 30))
        b.autoresizingMask = [.minXMargin, .maxXMargin]
        let c = NSView(frame: NSRect(x: 10, y: 10, width: 30, height: 30))
        parent.addSubview(a); parent.addSubview(b); parent.addSubview(c)
        parent.setFrameSize(NSSize(width: 200, height: 150))
        #expect(a.frame == NSRect(x: 10, y: 10, width: 130, height: 30))
        // margins 10 and 60 share +100 as 1:6
        #expect(abs(b.frame.minX - (10 + 100.0 * 10 / 70)) < 1e-9 && b.frame.width == 30 && b.frame.minY == 20)
        #expect(c.frame == NSRect(x: 10, y: 10, width: 30, height: 30))
    }

    /// Tab goes top to bottom, then left to right, when the app linked no
    /// loop; Shift-Tab goes back; an explicit loop wins.
    @Test func tabWalksTheKeyViewLoop() {
        _ = freshApp()
        let w = window(NSSize(width: 300, height: 200))
        let top = Probe("top", NSRect(x: 10, y: 150, width: 50, height: 20), focusable: true)
        let left = Probe("left", NSRect(x: 10, y: 100, width: 50, height: 20), focusable: true)
        let right = Probe("right", NSRect(x: 100, y: 100, width: 50, height: 20), focusable: true)
        let label = Probe("label", NSRect(x: 10, y: 50, width: 50, height: 20))
        for v in [right, label, left, top] { w.contentView!.addSubview(v) }
        w.makeKeyAndOrderFront(nil)
        NSApp.sendEvent(key("\t", in: w)); #expect(w.firstResponder === top)
        NSApp.sendEvent(key("\t", in: w)); #expect(w.firstResponder === left)
        NSApp.sendEvent(key("\t", in: w)); #expect(w.firstResponder === right)
        NSApp.sendEvent(key("\t", in: w)); #expect(w.firstResponder === top)
        NSApp.sendEvent(key("\t", .shift, in: w)); #expect(w.firstResponder === right)
        top.nextKeyView = right
        _ = w.makeFirstResponder(top)
        NSApp.sendEvent(key("\t", in: w)); #expect(w.firstResponder === right)
    }

    @Test func returnAndEscapeGoToTheDefaultAndCancelButtons() {
        _ = freshApp()
        let w = window()
        let ok = Probe("ok", NSRect(x: 200, y: 10, width: 80, height: 20))
        ok.equivalent = "\r"
        let field = Probe("field", NSRect(x: 10, y: 100, width: 100, height: 20), focusable: true)
        var cancelled = 0
        field.onCancel = { cancelled += 1 }
        w.contentView!.addSubview(ok)
        w.contentView!.addSubview(field)
        w.makeKeyAndOrderFront(nil)
        _ = w.makeFirstResponder(field)
        NSApp.sendEvent(key("\r", in: w))
        #expect(ok.log == ["equivalent ok"])
        NSApp.sendEvent(key("\u{1b}", in: w))
        #expect(cancelled == 1)
    }
}
