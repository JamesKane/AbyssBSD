// SPDX-License-Identifier: BSD-2-Clause
//
// What views are asked to draw, and scrolling (PHASE4 S5.1, S5.2).

import Testing
@_spi(Otorongo) @testable import AppKit

/// Fills itself, and remembers what it was asked to draw.
@MainActor
private class Sheet: NSView {
    var flipped = true
    var asked: [NSRect] = []
    var needed: [Bool] = []
    var probe: NSRect?
    override var isFlipped: Bool { flipped }

    override func draw(_ dirtyRect: NSRect) {
        asked.append(dirtyRect)
        if let probe { needed.append(needsToDraw(probe)) }
    }

    convenience init(_ width: CGFloat, _ height: CGFloat, flipped: Bool = true) {
        self.init(frame: NSRect(x: 0, y: 0, width: width, height: height))
        self.flipped = flipped
    }
}

/// The windows `scrolling` makes: never shown, so something must hold them.
@MainActor private var madeWindows: [NSWindow] = []

/// A 200 x 100 scroll view over `document`, in a window.
@MainActor
private func scrolling(_ document: NSView, vertical: Bool = true, horizontal: Bool = false,
                       autohides: Bool = false) -> (NSWindow, NSScrollView) {
    _ = freshApp()
    let w = window()
    madeWindows = [w]
    let scroll = NSScrollView(frame: NSRect(x: 10, y: 10, width: 200, height: 100))
    scroll.hasVerticalScroller = vertical
    scroll.hasHorizontalScroller = horizontal
    scroll.autohidesScrollers = autohides
    scroll.documentView = document
    w.contentView?.addSubview(scroll)
    return (w, scroll)
}

@MainActor
private func wheel(_ view: NSView, dx: CGFloat = 0, dy: CGFloat = 0) {
    view.scrollWheel(with: NSEvent._scrollEvent(location: .zero, deltaX: dx, deltaY: dy, modifierFlags: [],
                                                timestamp: 0, windowNumber: view.window?.windowNumber ?? 0))
}

@MainActor @Suite(.serialized) struct DirtyRectTests {
    @Test func invalidRectanglesAddUpWithinTheBoundsAndDrawingClearsThem() {
        _ = freshApp()
        let w = window()
        let v = Sheet(100, 80)
        w.contentView?.addSubview(v)
        w.orderFront(nil)
        w.display()
        #expect(!v.needsDisplay && v._invalidRect == .zero)
        v.setNeedsDisplay(NSRect(x: -10, y: -10, width: 20, height: 20))
        #expect(v.needsDisplay && v._invalidRect == NSRect(x: 0, y: 0, width: 10, height: 10))
        v.setNeedsDisplay(NSRect(x: 50, y: 60, width: 100, height: 100))
        #expect(v._invalidRect == NSRect(x: 0, y: 0, width: 100, height: 80))
        v.needsDisplay = false
        v.setNeedsDisplay(NSRect(x: 500, y: 0, width: 5, height: 5))
        #expect(!v.needsDisplay, "outside the view")
        v.needsDisplay = true
        w.displayIfNeeded()
        #expect(!v.needsDisplay)
    }

    @Test func aViewIsAskedOnlyForWhatShowsAndNotAtAllWhenNothingDoes() {
        _ = freshApp()
        let w = window()
        let box = Sheet(100, 100)
        let big = Sheet(300, 400)
        let gone = Sheet(10, 10)
        gone.setFrameOrigin(NSPoint(x: 200, y: 200))
        big.probe = NSRect(x: 0, y: 300, width: 10, height: 10)
        box.addSubview(big)
        box.addSubview(gone)
        w.contentView?.addSubview(box)
        w.orderFront(nil)
        (box.asked, big.asked, gone.asked, big.needed) = ([], [], [], [])
        w.display()
        #expect(box.asked == [NSRect(x: 0, y: 0, width: 100, height: 100)])
        #expect(big.asked == [NSRect(x: 0, y: 0, width: 100, height: 100)])
        #expect(big.needed == [false])
        #expect(gone.asked.isEmpty)
        #expect(big.visibleRect == NSRect(x: 0, y: 0, width: 100, height: 100))
        #expect(gone.visibleRect == .zero)
        big.isHidden = true
        #expect(big.visibleRect == .zero)
    }

    /// With clipping off, a view that sticks out of its parent is drawn and
    /// visible there.
    /// A bordered scroll view made with no size, given an outline before it is
    /// laid out: nothing of it shows. (Its clip view was put at the infinite
    /// origin of CGRect.null, the inset of a rectangle smaller than its
    /// border, and the outline's visible part trapped.)
    @Test func aTableInAScrollViewOfNoSizeShowsNothing() {
        let scroll = NSScrollView(frame: .zero)
        scroll.hasVerticalScroller = true
        scroll.borderType = .bezelBorder
        let table = NSOutlineView(frame: .zero)
        table.rowHeight = 18
        for w in [250.0, 270.0] {
            let c = NSTableColumn(identifier: NSUserInterfaceItemIdentifier("\(w)"))
            c.width = CGFloat(w)
            table.addTableColumn(c)
        }
        scroll.documentView = table
        #expect(table.visibleRect == .zero)
        scroll.frame = NSRect(x: 0, y: 0, width: 200, height: 100)
        #expect(!table.visibleRect.isEmpty)
    }

    @Test func aParentThatDoesNotClipLeavesItsSubviewsAlone() {
        _ = freshApp()
        let w = window()
        let box = Sheet(20, 20)
        box.clipsToBounds = false
        let out = Sheet(40, 10)
        box.addSubview(out)
        w.contentView?.addSubview(box)
        #expect(out.visibleRect == NSRect(x: 0, y: 0, width: 40, height: 10))
        box.clipsToBounds = true
        #expect(out.visibleRect == NSRect(x: 0, y: 0, width: 20, height: 10))
    }
}

@MainActor @Suite(.serialized) struct ScrollViewTests {
    @Test func aFlippedDocumentStartsAtItsTopAndAnotherAtItsBottom() {
        let (_, flipped) = scrolling(Sheet(185, 500))
        #expect(flipped.documentVisibleRect == NSRect(x: 0, y: 0, width: 185, height: 100))
        #expect(flipped.verticalScroller?.doubleValue == 0)
        let (_, upright) = scrolling(Sheet(185, 500, flipped: false))
        #expect(upright.documentVisibleRect == NSRect(x: 0, y: 0, width: 185, height: 100))
        #expect(upright.verticalScroller?.doubleValue == 1, "its bottom is the scroller's end")
    }

    @Test func theScrollersTakeTheirRoomAndHideWhenAskedAndUnneeded() {
        let (_, both) = scrolling(Sheet(600, 500), horizontal: true)
        #expect(both.contentSize == NSSize(width: 185, height: 85))
        #expect(both.verticalScroller?.frame == NSRect(x: 185, y: 0, width: 15, height: 85))
        #expect(both.horizontalScroller?.frame == NSRect(x: 0, y: 85, width: 185, height: 15))
        both.borderType = .lineBorder
        #expect(both.contentSize == NSSize(width: 183, height: 83))

        let small = Sheet(100, 50)
        let (_, auto) = scrolling(small, horizontal: true, autohides: true)
        #expect(auto.contentSize == NSSize(width: 200, height: 100))
        #expect(auto.verticalScroller?.isHidden == true && auto.horizontalScroller?.isHidden == true)
        // Taller than the room: the vertical one comes. Then too wide for
        // what it leaves: the other comes too.
        small.setFrameSize(NSSize(width: 190, height: 300))
        #expect(auto.verticalScroller?.isHidden == false && auto.horizontalScroller?.isHidden == false)
        small.setFrameSize(NSSize(width: 100, height: 50))
        #expect(auto.contentSize == NSSize(width: 200, height: 100))
    }

    @Test func theKnobSaysHowMuchShowsAndWhere() throws {
        let doc = Sheet(185, 400)
        let (_, scroll) = scrolling(doc)
        let bar = try #require(scroll.verticalScroller)
        #expect(bar.isEnabled && bar.knobProportion == 0.25 && bar.doubleValue == 0)
        scroll.contentView.scroll(to: NSPoint(x: 0, y: 150))
        #expect(bar.doubleValue == 0.5)
        doc.setFrameSize(NSSize(width: 185, height: 50))
        #expect(!bar.isEnabled && scroll.documentVisibleRect.minY == 0, "back within what is left")
    }

    @Test func theWheelMovesWithinTheDocumentAndPassesOnWhatItCannot() {
        let doc = Sheet(185, 400)
        let (_, scroll) = scrolling(doc)
        // Turned down: a negative delta, the view goes further down.
        wheel(doc, dy: -30)
        #expect(scroll.documentVisibleRect.minY == 30)
        wheel(doc, dy: 1000)
        #expect(scroll.documentVisibleRect.minY == 0)
        wheel(doc, dy: -1000)
        #expect(scroll.documentVisibleRect.minY == 300)

        // Inside another scroll view: at its end it moves the outer one.
        let outerDoc = Sheet(185, 600)
        let (_, outer) = scrolling(outerDoc)
        let innerDoc = Sheet(50, 200)
        let inner = NSScrollView(frame: NSRect(x: 0, y: 0, width: 50, height: 100))
        inner.documentView = innerDoc
        outerDoc.addSubview(inner)
        wheel(innerDoc, dy: -100)
        #expect(inner.documentVisibleRect.minY == 100 && outer.documentVisibleRect.minY == 0)
        wheel(innerDoc, dy: -40)
        #expect(outer.documentVisibleRect.minY == 40)
    }

    @Test func theWheelGoesTheSameWayOverADocumentThatIsNotFlipped() {
        let doc = Sheet(185, 400, flipped: false)
        let (_, scroll) = scrolling(doc)
        wheel(doc, dy: 20)          // turned up, from the bottom
        #expect(scroll.documentVisibleRect.minY == 20)
        wheel(doc, dy: -50)
        #expect(scroll.documentVisibleRect.minY == 0)
    }

    @Test func aViewScrollsItselfIntoSight() {
        let doc = Sheet(400, 400)
        let item = Sheet(20, 20)
        item.setFrameOrigin(NSPoint(x: 300, y: 250))
        doc.addSubview(item)
        let (_, scroll) = scrolling(doc, horizontal: true)
        #expect(item.visibleRect == .zero && item.enclosingScrollView === scroll)
        #expect(item.scrollToVisible(item.bounds))
        // As little as shows it: its far edges at the view's.
        #expect(scroll.documentVisibleRect.maxX == 320 && scroll.documentVisibleRect.maxY == 270)
        #expect(!item.scrollToVisible(item.bounds))
        doc.scroll(NSPoint(x: 0, y: 10))
        #expect(scroll.documentVisibleRect.origin == NSPoint(x: 0, y: 10))
        doc.scroll(NSPoint(x: -50, y: 5000))
        #expect(scroll.documentVisibleRect.origin == NSPoint(x: 0, y: 315))
        // One too big to show whole shows its start.
        #expect(doc.scrollToVisible(NSRect(x: 100, y: 40, width: 300, height: 200)))
        #expect(scroll.documentVisibleRect.origin == NSPoint(x: 100, y: 40))
    }

    @Test func aDocumentIsAskedToDrawOnlyWhatIsScrolledIntoView() {
        let doc = Sheet(185, 2000)
        let (w, scroll) = scrolling(doc)
        w.orderFront(nil)
        scroll.contentView.scroll(to: NSPoint(x: 0, y: 700))
        doc.asked = []
        w.display()
        #expect(doc.asked == [NSRect(x: 0, y: 700, width: 185, height: 100)])
    }

    @Test func scrollingPostsTheBoundsNotificationUnlessToldNot() {
        let (_, scroll) = scrolling(Sheet(185, 500))
        nonisolated(unsafe) var heard = 0
        let token = NotificationCenter.default.addObserver(forName: NSView.boundsDidChangeNotification,
                                                           object: scroll.contentView, queue: nil) { _ in
            heard += 1
        }
        defer { NotificationCenter.default.removeObserver(token) }
        scroll.contentView.scroll(to: NSPoint(x: 0, y: 5))
        scroll.contentView.scroll(to: NSPoint(x: 0, y: 5))
        scroll.contentView.postsBoundsChangedNotifications = false
        scroll.contentView.scroll(to: NSPoint(x: 0, y: 9))
        #expect(heard == 1)
    }
}

@MainActor @Suite(.serialized) struct ScrollerTests {
    /// Press, release and drag in a scroller's own coordinates.
    private func press(_ bar: NSScroller, at p: NSPoint, flags: NSEvent.ModifierFlags = [],
                       dragTo: NSPoint? = nil) {
        func event(_ type: NSEvent.EventType, _ at: NSPoint) -> NSEvent {
            NSEvent.mouseEvent(with: type, location: bar.convert(at, to: nil), modifierFlags: flags, timestamp: 0,
                               windowNumber: bar.window?.windowNumber ?? 0, context: nil, eventNumber: 0,
                               clickCount: 1, pressure: 1)!
        }
        bar.mouseDown(with: event(.leftMouseDown, p))
        if let dragTo { bar.mouseDragged(with: event(.leftMouseDragged, dragTo)) }
        bar.mouseUp(with: event(.leftMouseUp, dragTo ?? p))
    }

    @Test func theArrowsTheChannelAndTheKnobScroll() throws {
        let (_, scroll) = scrolling(Sheet(185, 400))
        let bar = try #require(scroll.verticalScroller)
        var y: CGFloat { scroll.documentVisibleRect.minY }
        // 100 tall: the channel is 68, both arrows after it.
        #expect(bar.rect(for: .knobSlot) == NSRect(x: 0, y: 0, width: 15, height: 68))
        #expect(bar.rect(for: .decrementLine) == NSRect(x: 0, y: 68, width: 15, height: 16))
        #expect(bar.rect(for: .incrementLine) == NSRect(x: 0, y: 84, width: 15, height: 16))
        // The knob stops 6 short of the channel's start.
        #expect(bar.rect(for: .knob) == NSRect(x: 0, y: 6, width: 15, height: 18), "no shorter than 18")
        press(bar, at: NSPoint(x: 7, y: 90))
        #expect(y == 10)
        press(bar, at: NSPoint(x: 7, y: 75))
        #expect(y == 0)
        // A page keeps 10 of what showed.
        press(bar, at: NSPoint(x: 7, y: 60))
        #expect(y == 90)
        press(bar, at: NSPoint(x: 7, y: 90), flags: .option)
        #expect(y == 180, "an arrow with Option is a page")
        // The knob, dragged the whole way and past.
        let knob = bar.rect(for: .knob)
        press(bar, at: NSPoint(x: 7, y: knob.midY), dragTo: NSPoint(x: 7, y: 500))
        #expect(y == 300 && bar.doubleValue == 1)
        #expect(!bar._isRepeating && bar.hitPart == .noPart)
    }

    @Test func aHeldChannelPagesUntilTheKnobIsUnderThePointer() throws {
        let (_, scroll) = scrolling(Sheet(185, 400))
        let bar = try #require(scroll.verticalScroller)
        let at = bar.convert(NSPoint(x: 7, y: 40), to: nil)
        bar.mouseDown(with: NSEvent.mouseEvent(with: .leftMouseDown, location: at, modifierFlags: [], timestamp: 0,
                                               windowNumber: 0, context: nil, eventNumber: 0, clickCount: 1,
                                               pressure: 1)!)
        #expect(bar._isRepeating)
        for _ in 0..<10 { bar._repeat(.incrementPage) }
        #expect(bar.testPart(at) == .knob && scroll.documentVisibleRect.minY < 300)
        scroll.removeFromSuperview()
        #expect(!bar._isRepeating, "leaving the window stops it")
    }

    /// The pieces are where the refcheck recipe for openfile's horizontal
    /// scroller has them: a channel of 349, then two arrows of 16.
    @Test func theLayoutIsTheReferenceRecipes() {
        let bar = NSScroller(frame: NSRect(x: 0, y: 0, width: 381, height: 15))
        bar.isEnabled = true
        bar.knobProportion = 135.0 / 343.0
        bar.doubleValue = 1
        #expect(bar.rect(for: .knobSlot) == NSRect(x: 0, y: 0, width: 349, height: 15))
        #expect(bar.rect(for: .knob) == NSRect(x: 214, y: 0, width: 135, height: 15))
        #expect(bar.rect(for: .decrementLine) == NSRect(x: 349, y: 0, width: 16, height: 15))
        #expect(bar.rect(for: .incrementLine) == NSRect(x: 365, y: 0, width: 16, height: 15))
        bar.doubleValue = 0
        #expect(bar.rect(for: .knob) == NSRect(x: 6, y: 0, width: 135, height: 15))
    }

    /// filemanager-2: 314 of 595 shows, from the top, in a channel of 282.
    @Test func theFindersKnobIsWhereTheReferenceHasIt() {
        let bar = NSScroller(frame: NSRect(x: 0, y: 0, width: 15, height: 314))
        bar.isEnabled = true
        bar.knobProportion = 314.0 / 595.0
        #expect(bar.rect(for: .knob) == NSRect(x: 0, y: 6, width: 15, height: 146))
    }

    @Test func aScrollViewDrawsItsScrollersAndItsDocument() throws {
        let doc = Sheet(185, 400)
        let (w, scroll) = scrolling(doc)
        w.orderFront(nil)
        w.display()
        let image = try #require((w._backend as? OffscreenWindowBackend)?.image)
        // The knob is blue where an empty channel is grey.
        let knob = scroll.verticalScroller!.convert(NSRect(x: 7, y: 9, width: 1, height: 1), to: nil)
        let (b, _, r, _) = pixel(image, Int(knob.midX), Int(CGFloat(image.height) - knob.midY))
        #expect(Int(b) > Int(r) + 40, "r \(r) b \(b)")
        doc.setFrameSize(NSSize(width: 185, height: 50))
        w.display()
        let after = try #require((w._backend as? OffscreenWindowBackend)?.image)
        let (b2, _, r2, _) = pixel(after, Int(knob.midX), Int(CGFloat(after.height) - knob.midY))
        #expect(abs(Int(b2) - Int(r2)) < 8, "r \(r2) b \(b2)")
    }
}

/// Rows 20 high: scrolling comes to rest on one.
@MainActor private final class Rows: NSView {
    override var isFlipped: Bool { true }
    override func adjustScroll(_ newVisible: NSRect) -> NSRect {
        var r = newVisible
        r.origin.y = (r.origin.y / 20).rounded() * 20
        return r
    }
}

@MainActor @Suite(.serialized) struct ScrollCompatibilityTests {
    @Test func aScrollersEveryValueIsItsPosition() {
        let scroller = NSScroller(frame: NSRect(x: 0, y: 0, width: 15, height: 100))
        scroller.doubleValue = 0.5
        #expect(scroller.floatValue == 0.5)
        scroller.floatValue = 1
        #expect(scroller.doubleValue == 1 && scroller.integerValue == 1 && scroller.intValue == 1)
    }

    @Test func theDocumentSaysWhereScrollingRests() throws {
        let rows = Rows(frame: NSRect(x: 0, y: 0, width: 185, height: 600))
        let (_, scroll) = scrolling(rows)
        wheel(scroll, dy: -33)
        #expect(scroll.contentView.bounds.origin.y == 40)
        // A program's scroll goes where it says.
        scroll.contentView.scroll(to: NSPoint(x: 0, y: 33))
        #expect(scroll.contentView.bounds.origin.y == 33)
    }

    @Test func autoscrollAskedOfTheClipViewOrAViewInIt() {
        let (w, scroll) = scrolling(Sheet(185, 600))
        let clip = scroll.contentView
        let below = clip.convert(NSPoint(x: 5, y: clip.bounds.maxY + 12), to: nil)
        let drag = NSEvent.mouseEvent(with: .leftMouseDragged, location: below, modifierFlags: [], timestamp: 0,
                                      windowNumber: w.windowNumber, context: nil, eventNumber: 0, clickCount: 1,
                                      pressure: 1)!
        #expect(clip.autoscroll(with: drag) && clip.bounds.origin.y == 12)
        #expect(scroll.documentView!.autoscroll(with: drag) && clip.bounds.origin.y > 12)
        #expect(!scroll.autoscroll(with: drag), "nothing above it scrolls")
    }
}
