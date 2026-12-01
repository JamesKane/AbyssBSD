// SPDX-License-Identifier: BSD-2-Clause
//
// NSToolbar and NSToolbarItem (PHASE4 S5.4).

import Testing
@_spi(Otorongo) @testable import AppKit
@_spi(Otorongo) import Appearance

private extension NSToolbarItem.Identifier {
    static let open = NSToolbarItem.Identifier("open")
    static let save = NSToolbarItem.Identifier("save")
    static let search = NSToolbarItem.Identifier("search")
    static let missing = NSToolbarItem.Identifier("missing")
}

@Responder
@MainActor
private class Actor: NSObject, NSToolbarDelegate, NSToolbarItemValidation, NSWindowDelegate {
    var defaults: [NSToolbarItem.Identifier] = [.open, .separator, .save]
    var asked: [String] = []
    var made: [NSToolbarItem.Identifier: NSToolbarItem] = [:]
    var log: [String] = []
    var refused: Set<String> = []
    var selectable: [NSToolbarItem.Identifier] = []
    var onValidate: ((NSToolbarItem) -> Void)?
    lazy var field = NSTextField(frame: NSRect(x: 0, y: 0, width: 130, height: 20))

    func toolbarDefaultItemIdentifiers(_ toolbar: NSToolbar) -> [NSToolbarItem.Identifier] { defaults }
    func toolbarSelectableItemIdentifiers(_ toolbar: NSToolbar) -> [NSToolbarItem.Identifier] { selectable }
    func toolbar(_ toolbar: NSToolbar, itemForItemIdentifier identifier: NSToolbarItem.Identifier,
                 willBeInsertedIntoToolbar flag: Bool) -> NSToolbarItem? {
        asked.append(identifier.rawValue)
        guard identifier != .missing else { return nil }
        let item = NSToolbarItem(itemIdentifier: identifier)
        item.label = identifier.rawValue.capitalized
        if identifier == .search {
            item.view = field
        } else {
            item.target = self
            item.action = "pressed:"
        }
        made[identifier] = item
        return item
    }
    func toolbarWillAddItem(_ notification: Notification) {
        log.append("add \((notification.userInfo!["item"] as! NSToolbarItem).itemIdentifier.rawValue)")
    }
    func toolbarDidRemoveItem(_ notification: Notification) {
        log.append("removed \((notification.userInfo!["item"] as! NSToolbarItem).itemIdentifier.rawValue)")
    }
    func validateToolbarItem(_ item: NSToolbarItem) -> Bool {
        onValidate?(item)
        return !refused.contains(item.itemIdentifier.rawValue)
    }
    func windowDidResize(_ notification: Notification) { log.append("resized") }
    @IBAction func pressed(_ sender: Any?) {
        log.append("pressed \((sender as! NSToolbarItem).itemIdentifier.rawValue)")
    }
}

@MainActor private var held: [AnyObject] = []

/// A window 400 wide with a toolbar of `actor`'s, on screen.
@MainActor
private func shown(_ actor: Actor, delegateLast: Bool = false) -> (NSWindow, NSToolbar) {
    _ = freshApp()
    let w = window()
    w.setContentSize(NSSize(width: 400, height: 200))
    let bar = NSToolbar(identifier: "test")
    if !delegateLast { bar.delegate = actor }
    w.toolbar = bar
    if delegateLast { bar.delegate = actor }
    w.makeKeyAndOrderFront(nil)
    held += [w, bar, actor]
    return (w, bar)
}

/// The middle of an item's view, in the window's coordinates.
@MainActor
private func middle(of item: NSToolbarItem, in w: NSWindow) -> NSPoint {
    let view = w._toolbarView!._view(for: item)!
    return view.convert(NSPoint(x: view.bounds.midX, y: view.bounds.midY), to: nil)
}

@MainActor @Suite(.serialized) struct ToolbarTests {
    @Test func theToolbarIsInTheFrameAndNotTheContent() {
        let actor = Actor()
        _ = freshApp()
        let w = window()
        w.delegate = actor
        held += [w, actor]
        let before = w.frame, content = w.contentView!.frame
        let bar = NSToolbar(identifier: "test")
        bar.delegate = actor
        w.toolbar = bar
        // The content stands; the frame grows below the top edge.
        #expect(w.contentView!.frame == content)
        #expect(w.frame.height == before.height + 56 && w.frame.maxY == before.maxY)
        #expect(w.frameRect(forContentRect: content).height == content.height + 23 + 56)
        #expect(w.contentRect(forFrameRect: w.frame).height == content.height)
        #expect(NSWindow.frameRect(forContentRect: content, styleMask: w.styleMask).height == content.height + 23)
        w.setContentSize(NSSize(width: 500, height: 100))
        #expect(w.frame.size == NSSize(width: 500, height: 179) && w.contentView!.frame.height == 100)
        #expect(w._toolbarView!.frame == NSRect(x: 0, y: 100, width: 500, height: 56))
        w.toggleToolbarShown(nil)
        #expect(!bar.isVisible && w._toolbarView == nil && w.frame.height == 123)
        #expect(w.contentView!.frame.height == 100 && bar.visibleItems == nil)
        w.toggleToolbarShown(nil)
        #expect(w.frame.height == 179 && bar.visibleItems?.count == 3)
        w.toolbar = nil
        #expect(w.frame.height == 123)
    }

    /// The system's size stands: the content gives up the toolbar's room.
    @Test func aSizeFromTheSystemIsSharedAndAZoomedWindowKeepsIts() {
        let (w, bar) = shown(Actor())
        w._backendConfigured(NSRect(x: 0, y: 0, width: 600, height: 400), zoomed: true)
        #expect(w.contentView!.frame.height == 321)
        #expect(w._toolbarView!.frame == NSRect(x: 0, y: 321, width: 600, height: 56))
        bar.isVisible = false
        #expect(w.frame.height == 400 && w.contentView!.frame.height == 377)
    }

    @Test func itemsAreAskedForOnceInEitherOrderAndStandAsMeasured() {
        for delegateLast in [false, true] {
            let actor = Actor()
            actor.defaults = [.open, .separator, .missing, .save]
            let (w, bar) = shown(actor, delegateLast: delegateLast)
            #expect(bar.items.map(\.itemIdentifier) == [.open, .separator, .save])
            #expect(bar.itemIdentifiers.count == 3 && actor.asked == ["open", "missing", "save"])
            #expect(actor.log.filter { $0.hasPrefix("add") } == ["add open", "add NSToolbarSeparatorItem", "add save"])
            let frames = bar.items.map { w._toolbarView!._view(for: $0)!.frame }
            let first = max(_ToolbarView.labelWidth("Open"), 32) + 12
            #expect(frames[0].minX == 6 && frames[0].width == first)
            #expect(frames[1].minX == 6 + first && frames[1].width == 16)
            #expect(frames[2].minX == 6 + first + 16)
        }
    }

    @Test func aClickOnAnItemSendsItsActionWithTheItem() {
        let actor = Actor()
        actor.selectable = [.save]
        let (w, bar) = shown(actor)
        actor.log = []
        click(middle(of: actor.made[.open]!, in: w), in: w)
        #expect(actor.log == ["pressed open"] && bar.selectedItemIdentifier == nil)
        click(middle(of: actor.made[.save]!, in: w), in: w)
        #expect(actor.log.last == "pressed save" && bar.selectedItemIdentifier == .save)
        // Let go outside it, nothing is sent.
        NSApp.sendEvent(mouse(.leftMouseDown, middle(of: actor.made[.open]!, in: w), in: w))
        NSApp.sendEvent(mouse(.leftMouseDragged, NSPoint(x: 300, y: 20), in: w))
        NSApp.sendEvent(mouse(.leftMouseUp, NSPoint(x: 300, y: 20), in: w))
        #expect(actor.log.count == 2)
    }

    @Test func itemsAreValidatedAfterAClickAndADisabledOneDoesNothing() {
        let actor = Actor()
        actor.refused = ["save"]
        let (w, bar) = shown(actor)
        #expect(actor.made[.open]!.isEnabled && !actor.made[.save]!.isEnabled)
        actor.log = []
        click(middle(of: actor.made[.save]!, in: w), in: w)
        #expect(actor.log.isEmpty)
        // What the click changed is seen when it ends.
        actor.refused = ["open"]
        click(NSPoint(x: 200, y: 50), in: w)
        #expect(!actor.made[.open]!.isEnabled && actor.made[.save]!.isEnabled)
        // An action with nowhere to go, and none at all.
        actor.made[.save]!.target = nil
        bar.validateVisibleItems()
        #expect(!actor.made[.save]!.isEnabled)
        actor.made[.save]!.action = nil
        actor.made[.save]!.target = actor
        bar.validateVisibleItems()
        #expect(!actor.made[.save]!.isEnabled)
        actor.made[.save]!.action = "pressed:"
        actor.made[.save]!.autovalidates = false
        bar.validateVisibleItems()
        #expect(actor.made[.save]!.isEnabled, "validateVisibleItems validates every visible item")
    }

    /// "If you disable automatic validation, toolbar items remain enabled".
    @Test func anItemThatDoesNotAutovalidateKeepsWhatItWasSet() {
        let actor = Actor()
        let (w, _) = shown(actor)
        let item = actor.made[.save]!
        item.autovalidates = false
        item.action = nil
        item.isEnabled = true
        click(NSPoint(x: 200, y: 50), in: w)
        #expect(item.isEnabled)
        item.isEnabled = false
        click(NSPoint(x: 200, y: 50), in: w)
        #expect(!item.isEnabled)
    }

    @Test func aValidationThatRenamesAnItemLaysTheToolbarOutAgain() {
        let actor = Actor()
        var turns = 0
        // A new name every time, which mustn't go round for ever.
        actor.onValidate = { item in
            if item.itemIdentifier == .open {
                turns += 1
                item.label = String(repeating: "m", count: 3 + turns % 5)
            }
        }
        let (w, _) = shown(actor)
        #expect(turns < 10)
        let item = actor.made[.open]!
        #expect(w._toolbarView!._view(for: item)!.frame.width == max(_ToolbarView.labelWidth(item.label), 32) + 12)
    }

    @Test func aViewItemHoldsItsViewWhichTakesTheKeyboard() {
        let actor = Actor()
        actor.defaults = [.open, .flexibleSpace, .search]
        let (w, bar) = shown(actor)
        let item = actor.made[.search]!, view = w._toolbarView!._view(for: item)!
        #expect(actor.field.superview === view && actor.field.window === w)
        // 130 and 12, ending 6 from the window's end (`mail-1`).
        #expect(view.frame.maxX == 394 && view.frame.width == 142)
        // Centred where an icon is: 22 rows down the 56.
        let centre = actor.field.convert(NSPoint(x: 0, y: actor.field.bounds.midY), to: nil).y
        #expect(w._toolbarView!.frame.maxY - centre == 22)
        actor.field.isEditable = true
        click(actor.field.convert(NSPoint(x: 20, y: 10), to: nil), in: w)
        #expect(w.firstResponder !== w && w.firstResponder != nil)
        let typing = w.firstResponder
        bar.insertItem(withItemIdentifier: .save, at: 0)
        #expect(w.firstResponder === typing, "a layout doesn't take the keyboard from a view that stays")
        bar.removeItem(identifier: .search)
        #expect(actor.field.superview == nil && actor.field.window == nil && w.firstResponder === w)
        #expect(actor.log.last == "removed search" && item.toolbar == nil)
    }

    @Test func whatDoesNotFitIsLeftOutFromTheEnd() {
        let actor = Actor()
        actor.defaults = [.open, .save, .search]
        let (w, bar) = shown(actor)
        #expect(bar.visibleItems?.count == 3 && actor.made[.search]!.isVisible)
        w.setContentSize(NSSize(width: 150, height: 200))
        #expect(bar.visibleItems?.map(\.itemIdentifier) == [.open, .save])
        #expect(actor.field.superview == nil && !actor.made[.search]!.isVisible && bar.items.count == 3)
        w.setContentSize(NSSize(width: 400, height: 200))
        #expect(bar.visibleItems?.count == 3 && actor.field.window === w)
    }

    @Test func theButtonInTheTitleBarShowsAndHidesTheToolbar() {
        let (w, bar) = shown(Actor())
        // 20 × 10, 9 in from the right and 6 down.
        func button() -> NSPoint { NSPoint(x: w.frame.width - 19, y: w.frame.height - 11) }
        #expect(w._frameKey.toolbarButton)
        click(button(), in: w)
        #expect(!bar.isVisible && w._frameKey.toolbarButton)
        click(button(), in: w)
        #expect(bar.isVisible)
        w.showsToolbarButton = false
        #expect(!w._frameKey.toolbarButton)
        click(button(), in: w)
        #expect(bar.isVisible)
        w.toolbar = nil
        #expect(!w._frameKey.toolbarButton)
    }

    @Test func aToolbarGivenToAnotherWindowLeavesTheFirst() {
        let actor = Actor()
        actor.defaults = [.search]
        let (w, bar) = shown(actor)
        let other = window()
        held.append(other)
        other.toolbar = bar
        #expect(w.toolbar == nil && w._toolbarView == nil && actor.field.window === other)
    }

    @Test func labelsAloneAndIconsAloneChangeTheHeight() {
        let actor = Actor()
        let (w, bar) = shown(actor)
        let content = w.contentView!.frame.height
        bar.displayMode = .labelOnly
        #expect(w._toolbarView!.frame.height == 25)
        bar.displayMode = .iconOnly
        #expect(w._toolbarView!.frame.height == 44)
        #expect(w._toolbarView!._view(for: actor.made[.open]!)!.frame.width == 44)
        bar.displayMode = .default
        #expect(w._toolbarView!.frame.height == 56 && w.contentView!.frame.height == content)
    }

    /// The band, its foot line and the divider, where `menu-1` has them.
    @Test func theBandIsDrawnUnderTheTitleBar() throws {
        let actor = Actor()
        let (w, _) = shown(actor)
        w.display()
        let image = try #require((w._backend as? OffscreenWindowBackend)?.image)
        // Rows from the top: the band from 23, its foot line at 78.
        func grey(_ x: Int, _ y: Int) -> UInt8 {
            let p = pixel(image, x, y)
            #expect(p.0 == p.1 && p.1 == p.2)
            return p.0
        }
        #expect(grey(300, 78) == 0xA3)
        #expect(grey(300, 24) == 0xFF && grey(300, 26) == 0xE9)
        let divider = Int(w._toolbarView!._view(for: w.toolbar!.items[1])!.frame.minX) + 8
        // Its dots: three rows apart, from the band's fourth row.
        #expect((26...28).contains { grey(divider, $0) == 0x80 })
    }
}
