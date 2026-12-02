// SPDX-License-Identifier: BSD-2-Clause
//
// NSPopUpButton and NSPopUpButtonCell (PHASE3 P3.6): thin subclasses of
// NSButton and NSButtonCell over `PopUpMenuModel`, which holds the items,
// the selection, the pull-down rules and the menu tracking.
//
// Drawn with the verified `popup` part (Phase 1; `popup.small` for small
// and mini control sizes, unverified), its label the selected item's title
// (a pull-down's first item). Pressing the button opens its menu over it
// through the menu surface provider; a choice selects the item (a pop-up
// list) and sends the button's action.

@_spi(Otorongo) internal import Appearance

#if OTO_OBJC
@objc(NSPopUpButtonCell) @objcMembers
#endif
@MainActor
open class NSPopUpButtonCell: NSButtonCell {
    @_spi(Otorongo) public let model: PopUpMenuModel

    public required init() {
        model = PopUpMenuModel()
        super.init()
    }

    public init(textCell string: String, pullsDown: Bool) {
        model = PopUpMenuModel(pullsDown: pullsDown)
        super.init()
        if !string.isEmpty { model.addItem(withTitle: string) }
    }

    open var pullsDown: Bool {
        get { model.pullsDown }
        set { model.pullsDown = newValue; controlView?.needsDisplay = true }
    }

    open var menu: NSMenu? { model.menu }

    /// The title shown: the selected item's, or a pull-down's first item's.
    open override var title: String {
        get { model.displayedTitle }
        set {
            // Setting the title of a pop-up list selects (or adds) that item;
            // of a pull-down, renames the first item.
            if pullsDown {
                if let first = model.item(at: 0) { first.title = newValue } else { model.addItem(withTitle: newValue) }
            } else if !model.selectItem(withTitle: newValue) {
                model.addItem(withTitle: newValue)
                model.selectItem(at: model.numberOfItems - 1)
            }
            controlView?.needsDisplay = true
        }
    }

    open override var objectValue: Any? {
        get { model.indexOfSelectedItem }
        set {
            switch newValue {
            case let i as Int: model.selectItem(at: i)
            case let d as Double: model.selectItem(at: Int(d))
            default: model.selectItem(at: -1)
            }
            controlView?.needsDisplay = true
        }
    }

    open override var stringValue: String {
        get { String(model.indexOfSelectedItem) }
        set { objectValue = Int(newValue) ?? -1 }
    }

    static let partHeight: CGFloat = 23

    open override var cellSize: NSSize {
        let f = font ?? NSFont.systemFont(ofSize: NSFont.systemFontSize)
        let widest = model.itemTitles.map { TextLine($0, font: f).width }.max() ?? 0
        return NSSize(width: (widest + 40).rounded(.up), height: Self.partHeight)
    }

    open override func draw(withFrame cellFrame: NSRect, in controlView: NSView) {
        guard let c = NSGraphicsContext.current?.cgContext else { return }
        var s: DrawState = []
        if !isEnabled { s.insert(.disabled) }
        if isHighlighted { s.insert(.pressed) }
        let part = controlSize == .regular ? "popup" : "popup.small"
        drawPart(part, state: PartState(s, label: model.displayedTitle, parameters: model.pullsDown ? ["pulldown": 1] : [:]), in: bezelRect(cellFrame),
                 flipped: controlView.isFlipped, context: c)
    }
}

#if OTO_OBJC
@objc(NSPopUpButton) @objcMembers
#endif
@Responder
@MainActor
open class NSPopUpButton: NSButton {
    open override class var cellClass: AnyClass? { NSPopUpButtonCell.self }

    var popUpCell: NSPopUpButtonCell? { cell as? NSPopUpButtonCell }
    var model: PopUpMenuModel? { popUpCell?.model }

    public override init(frame frameRect: NSRect) {
        super.init(frame: frameRect)
    }

    public convenience init(frame frameRect: NSRect, pullsDown flag: Bool) {
        self.init(frame: frameRect)
        pullsDown = flag
    }

    open var pullsDown: Bool {
        get { popUpCell?.pullsDown ?? false }
        set { popUpCell?.pullsDown = newValue }
    }

    /// The button's menu. Setting it replaces the items with copies of the
    /// new menu's (titles, tags, represented objects, states).
    open var menu: NSMenu? {
        get { model?.menu }
        set {
            guard let model else { return }
            model.removeAllItems()
            for item in newValue?.items ?? [] {
                model.addItem(withTitle: item.title)
                let copy = model.item(at: model.numberOfItems - 1)
                copy?.tag = item.tag
                copy?.representedObject = item.representedObject
                copy?.state = item.state
                copy?.isEnabled = item.isEnabled
            }
            needsDisplay = true
        }
    }

    // MARK: Items

    open var numberOfItems: Int { model?.numberOfItems ?? 0 }
    open var itemArray: [NSMenuItem] { model?.itemArray ?? [] }
    open var itemTitles: [String] { model?.itemTitles ?? [] }
    open var lastItem: NSMenuItem? { itemArray.last }

    open func addItem(withTitle title: String) { model?.addItem(withTitle: title); needsDisplay = true }
    open func addItems(withTitles itemTitles: [String]) { model?.addItems(withTitles: itemTitles); needsDisplay = true }
    open func insertItem(withTitle title: String, at index: Int) {
        model?.insertItem(withTitle: title, at: index); needsDisplay = true
    }
    open func removeItem(at index: Int) { model?.removeItem(at: index); needsDisplay = true }
    open func removeItem(withTitle title: String) {
        guard let i = model?.indexOfItem(withTitle: title), i >= 0 else { return }
        removeItem(at: i)
    }
    open func removeAllItems() { model?.removeAllItems(); needsDisplay = true }

    open func item(at index: Int) -> NSMenuItem? { model?.item(at: index) }
    open func item(withTitle title: String) -> NSMenuItem? { model?.item(withTitle: title) }
    open func itemTitle(at index: Int) -> String { item(at: index)?.title ?? "" }
    open func indexOfItem(withTitle title: String) -> Int { model?.indexOfItem(withTitle: title) ?? -1 }
    open func indexOfItem(withTag tag: Int) -> Int { model?.indexOfItem(withTag: tag) ?? -1 }
    open func index(of item: NSMenuItem) -> Int { itemArray.firstIndex { $0 === item } ?? -1 }

    // MARK: Selection

    open var selectedItem: NSMenuItem? { model?.selectedItem }
    open var indexOfSelectedItem: Int { model?.indexOfSelectedItem ?? -1 }
    open var titleOfSelectedItem: String? { model?.titleOfSelectedItem }

    open func selectItem(at index: Int) { model?.selectItem(at: index); needsDisplay = true }
    open func selectItem(_ item: NSMenuItem?) { model?.selectItem(item); needsDisplay = true }
    open func selectItem(withTitle title: String) { _ = model?.selectItem(withTitle: title); needsDisplay = true }

    @discardableResult
    open func selectItem(withTag tag: Int) -> Bool {
        let i = indexOfItem(withTag: tag)
        guard i >= 0 else { return false }
        selectItem(at: i)
        return true
    }

    open override var title: String {
        get { popUpCell?.title ?? "" }
        set { popUpCell?.title = newValue }
    }

    // MARK: Events

    /// The menu open now, if any (tests).
    @_spi(Otorongo) public private(set) var openTracker: MenuTracker?

    /// Pressing the button opens its menu over it; a choice selects the item
    /// (a pop-up list) and sends the button's action.
    open override func mouseDown(with event: NSEvent) {
        guard isEnabled, let model, let window else { return }
        highlight(true)
        openTracker = model.beginTracking(in: window, buttonFrame: convert(bounds, to: nil)) { [weak self] item in
            guard let self else { return }
            self.openTracker = nil
            self.highlight(false)
            self.needsDisplay = true
            if item != nil { self.sendAction(self.action, to: self.target) }
        }
        if openTracker == nil { highlight(false) }
    }

    open override func mouseDragged(with event: NSEvent) {}
    open override func mouseUp(with event: NSEvent) {}

    /// Clicking from code opens the menu, as a press does.
    @IBAction open override func performClick(_ sender: Any?) {
        guard isEnabled, let window else { return }
        let p = convert(NSPoint(x: bounds.midX, y: bounds.midY), to: nil)
        guard let e = NSEvent.mouseEvent(with: .leftMouseDown, location: p, modifierFlags: [], timestamp: 0,
                                         windowNumber: window.windowNumber, context: nil, eventNumber: 0,
                                         clickCount: 1, pressure: 1) else { return }
        mouseDown(with: e)
    }
}
