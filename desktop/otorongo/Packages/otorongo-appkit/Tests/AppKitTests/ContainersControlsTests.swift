// SPDX-License-Identifier: BSD-2-Clause
//
// PHASE5 T2: progress indicator, stepper, colour well, tab view, split view
// and browser.

import Testing
@testable @_spi(Otorongo) import AppKit

@MainActor
private final class Tree: NSBrowserDelegate {
    let kids: [String: [String]] = [
        "": ["Applications", "Documents", "readme"],
        "Applications": ["Chess", "Mail"],
        "Documents": ["a", "b", "c"],
    ]
    func browser(_ browser: NSBrowser, numberOfChildrenOfItem item: Any?) -> Int { kids[(item as? String) ?? ""]?.count ?? 0 }
    func browser(_ browser: NSBrowser, child index: Int, ofItem item: Any?) -> Any { kids[(item as? String) ?? ""]![index] }
    func browser(_ browser: NSBrowser, isLeafItem item: Any?) -> Bool { kids[(item as? String) ?? ""] == nil }
    func browser(_ browser: NSBrowser, objectValueForItem item: Any?) -> Any? { item }
}

@MainActor @Suite(.serialized)
struct ContainersControlsTests {
    @Test func progressFillScalesAndClamps() {
        let p = NSProgressIndicator(frame: NSRect(x: 0, y: 0, width: 104, height: 19))
        p.doubleValue = 50
        #expect(p.fillWidth == 50)
        p.doubleValue = 500
        #expect(p.doubleValue == 100)
        #expect(p.fillWidth == 100)
        p.doubleValue = -3
        #expect(p.doubleValue == 0)
    }

    @Test func progressBarDrawsBlueFill() {
        let p = NSProgressIndicator(frame: NSRect(x: 0, y: 0, width: 104, height: 19))
        p.doubleValue = 50
        let img = drawn(104, 19, flipped: true) { _ in p.draw(p.bounds) }
        #expect(img.at(20, 9).b > img.at(20, 9).r)           // filled: blue
        #expect(abs(Int(img.at(90, 9).r) - Int(img.at(90, 9).b)) < 8)  // empty: grey
    }

    @Test func indeterminateAdvancesWhileAnimating() {
        let p = NSProgressIndicator(frame: NSRect(x: 0, y: 0, width: 104, height: 19))
        p.isIndeterminate = true
        p.startAnimation(nil)
        let before = p.phase
        p.advance()
        #expect(p.phase != before)
        p.stopAnimation(nil)
        #expect(!p.isAnimating)
    }

    @Test func stepperStepsWrapsAndClamps() {
        let s = NSStepper(frame: NSRect(x: 0, y: 0, width: 15, height: 24))
        s.minValue = 0; s.maxValue = 2; s.autorepeat = false
        s.step(1); s.step(1)
        #expect(s.integerValue == 2)
        s.step(1)
        #expect(s.integerValue == 0)       // wraps
        s.valueWraps = false
        s.step(-1)
        #expect(s.integerValue == 0)       // stays
    }

    @Test func stepperClickHalves() {
        _ = freshApp()
        let w = window()
        let s = NSStepper(frame: NSRect(x: 10, y: 10, width: 15, height: 24))
        s.autorepeat = false
        s.minValue = 0; s.maxValue = 10; s.doubleValue = 5
        w.contentView?.addSubview(s)
        w.makeKeyAndOrderFront(nil)
        let h = w.contentView!.bounds.height
        // Top half (view is flipped, the content view not necessarily): find by conversion.
        let up = s.convert(NSPoint(x: 7, y: 4), to: nil)
        click(up, in: w)
        #expect(s.integerValue == 6)
        let down = s.convert(NSPoint(x: 7, y: 20), to: nil)
        click(down, in: w)
        #expect(s.integerValue == 5)
        _ = h
    }

    @Test func colorWellActivatesExclusively() {
        _ = freshApp()
        let w = window()
        let a = NSColorWell(frame: NSRect(x: 0, y: 0, width: 44, height: 23))
        let b = NSColorWell(frame: NSRect(x: 60, y: 0, width: 44, height: 23))
        w.contentView?.addSubview(a); w.contentView?.addSubview(b)
        a.activate(true); b.activate(true)
        #expect(!a.isActive && b.isActive)
    }

    @Test func tabViewSelectsAndNotifies() {
        let tv = NSTabView(frame: NSRect(x: 0, y: 0, width: 300, height: 200))
        let one = NSTabViewItem(identifier: "one"); one.label = "One"; one.view = NSView(frame: .zero)
        let two = NSTabViewItem(identifier: "two"); two.label = "Two"; two.view = NSView(frame: .zero)
        tv.addTabViewItem(one); tv.addTabViewItem(two)
        #expect(tv.selectedTabViewItem === one)
        #expect(one.view?.superview === tv)
        tv.selectTabViewItem(at: 1)
        #expect(tv.selectedTabViewItem === two)
        #expect(one.view?.superview == nil && two.view?.superview === tv)
        #expect(two.view?.frame == tv.contentRect)
        tv.selectNextTabViewItem(nil)
        #expect(tv.selectedTabViewItem === one)
        tv.removeTabViewItem(one)
        #expect(tv.selectedTabViewItem === two)
    }

    @Test func tabViewClickSelectsTab() {
        let tv = NSTabView(frame: NSRect(x: 0, y: 0, width: 300, height: 200))
        for l in ["One", "Two"] { let i = NSTabViewItem(); i.label = l; tv.addTabViewItem(i) }
        let r = tv.tabRects()
        #expect(r.count == 2)
        #expect(tv.tabViewItem(at: NSPoint(x: r[1].1.midX, y: 10)) === r[1].0)
        #expect(tv.tabViewItem(at: NSPoint(x: 1, y: 10)) == nil)
    }

    @Test func splitViewLaysOutAndMovesDivider() {
        let sv = NSSplitView(frame: NSRect(x: 0, y: 0, width: 300, height: 100))
        sv.isVertical = true
        sv.dividerStyle = .thin
        let a = NSView(frame: NSRect(x: 0, y: 0, width: 100, height: 100))
        let b = NSView(frame: NSRect(x: 0, y: 0, width: 100, height: 100))
        sv.addSubview(a); sv.addSubview(b)
        sv.adjustSubviews()
        #expect(a.frame.width + b.frame.width + 1 == 300)
        sv.setPosition(100, ofDividerAt: 0)
        #expect(a.frame.width == 100)
        #expect(b.frame.minX == 101 && b.frame.maxX == 300)
        sv.setPosition(5, ofDividerAt: 0)            // below the minimum: held there
        #expect(a.frame.width == sv.minimumPaneLength)
    }

    @Test func splitViewResizeKeepsProportions() {
        let sv = NSSplitView(frame: NSRect(x: 0, y: 0, width: 200, height: 100))
        sv.isVertical = true; sv.dividerStyle = .thin
        sv.addSubview(NSView(frame: NSRect(x: 0, y: 0, width: 50, height: 100)))
        sv.addSubview(NSView(frame: NSRect(x: 0, y: 0, width: 150, height: 100)))
        sv.adjustSubviews()
        sv.setFrameSize(NSSize(width: 400, height: 100))
        let w = sv.subviews.map(\.frame.width)
        #expect(w.reduce(0, +) + 1 == 400)
        #expect(w[0] < w[1])
    }

    @Test func browserOpensColumnsAndFindsPath() {
        let t = Tree()
        let b = NSBrowser(frame: NSRect(x: 0, y: 0, width: 600, height: 300))
        b.delegate = t
        b.loadColumnZero()
        #expect(b.lastColumn == 0)
        b.selectRow(1, inColumn: 0)                  // a folder opens a column
        #expect(b.lastColumn == 1)
        #expect(b.numberOfRows(inColumn: 1) == 3)
        b.selectRow(2, inColumn: 0)                  // a leaf opens none
        #expect(b.lastColumn == 0)
        #expect(b.path() == "/readme")
        #expect(b.setPath("/Documents/b"))
        #expect(b.selectedColumn == 1 && b.selectedRow(inColumn: 1) == 1)
        #expect(!b.setPath("/Nowhere"))
    }

    @Test func browserClickAndKeys() {
        _ = freshApp()
        let t = Tree()
        let w = window(NSSize(width: 500, height: 300))
        let b = NSBrowser(frame: NSRect(x: 0, y: 0, width: 500, height: 300))
        b.delegate = t
        b.loadColumnZero()
        w.contentView?.addSubview(b)
        w.makeKeyAndOrderFront(nil)
        let list = b.columns[0].list
        click(list.convert(NSPoint(x: 20, y: 18 * 1 + 9), to: nil), in: w)
        #expect(b.selectedRow(inColumn: 0) == 1)
        #expect(b.lastColumn == 1)
        #expect(w.firstResponder === b)
        NSApp.sendEvent(key("\u{f703}", in: w))      // right: into the next column
        #expect(b.selectedColumn == 1)
        NSApp.sendEvent(key("\u{f701}", in: w))      // down
        #expect(b.selectedRow(inColumn: 1) == 1)
        NSApp.sendEvent(key("\u{f702}", in: w))      // left: back
        #expect(b.selectedColumn == 0 && b.lastColumn == 1)
    }

    @Test func browserDrawsFocusedAndPathSelection() {
        let t = Tree()
        let b = NSBrowser(frame: NSRect(x: 0, y: 0, width: 600, height: 100))
        b.delegate = t
        b.loadColumnZero()
        b.selectRow(0, inColumn: 0)
        b.selectRow(0, inColumn: 1)
        let l0 = b.columns[0].list, l1 = b.columns[1].list
        let i0 = drawn(190, 100, flipped: true) { _ in l0.draw(l0.bounds) }
        let i1 = drawn(190, 100, flipped: true) { _ in l1.draw(l1.bounds) }
        // Row 0 spans y 0–17: grey path selection in the first column, blue focused in the second.
        #expect(i0.at(150, 85).isNear(Pixel(r: 0xd0, g: 0xd0, b: 0xd0, a: 255), within: 3))
        #expect(i1.at(150, 85).isNear(Pixel(r: 0xbf, g: 0xd8, b: 0xfa, a: 255), within: 3))
    }
}

@MainActor @Suite(.serialized)
struct BrowserScrollTests {
    @Test func aColumnScrollsToAnOffsetAndReportsIt() {
        let t = Tree()
        let b = NSBrowser(frame: NSRect(x: 0, y: 0, width: 600, height: 36))
        b.delegate = t
        b.loadColumnZero()
        b.selectRow(0, inColumn: 0)
        #expect(b.scrollOffset(ofColumn: 0) == 0)
        b.scrollColumn(0, toOffset: 18)
        #expect(b.scrollOffset(ofColumn: 0) == 18)
    }
}
