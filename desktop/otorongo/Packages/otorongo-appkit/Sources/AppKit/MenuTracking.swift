// SPDX-License-Identifier: BSD-2-Clause
//
// Menu tracking (PHASE3 P3.6): a pop-up or context menu open on screen,
// its highlighted row, its submenus and its keys. The behaviour is ADE's
// AquaMenu (AbyssBSD desktop/de/aqua/AquaMenu.swift and Commands.swift,
// 381a0bc4, relicensed BSD-2-Clause by the owner): rows of 19 px with 4 px
// above the first and below the last, separators of 12 px; disabled rows
// and separators are skipped by the arrow keys; a submenu opens on hover or
// → / Return; ← closes it; Escape ends the whole chain; the keys go to the
// deepest menu the person moved into; choose on release.
//
// Where a menu is shown is the backend's: `MenuSurfaceProvider`, which the
// window backend provider may also be. Under Wayland a menu is an
// `xdg_popup` (the Wayland backend's job); offscreen it is a bitmap tests
// drive by calling the tracker. Geometry and colours are measured from the
// 10.2 references (Themes/Aqua/METRICS.md, "Menu" rows).

@_spi(Otorongo) import CoreGraphics
@_spi(Otorongo) internal import Appearance
@_spi(Otorongo) internal import OtoText

// MARK: - Metrics

/// A menu's measured geometry (METRICS.md, `full`).
@_spi(Otorongo)
public enum MenuMetrics {
    public static let itemHeight: CGFloat = 19
    public static let separatorHeight: CGFloat = 12
    /// Above the first row and below the last.
    public static let padding: CGFloat = 4
    /// Item text: 14 pt, ink from 22 px in; the pen starts a pixel earlier.
    public static let fontSize: CGFloat = 14
    public static let titleX: CGFloat = 21
    /// The room a menu with pictures gives them, before every title: a
    /// 16-point square and a gap. No reference shows one (unverified).
    public static let imageRoom: CGFloat = 20
    /// The baseline, from the item's top.
    public static let baseline: CGFloat = 13
    /// Key equivalents end this far inside the right edge.
    public static let keyRightInset: CGFloat = 13
    /// Between the longest title, keyed or not, and the key column (full:
    /// "About Address Book" ends 12 px before ⌘H and ⌘Q; PHASE4 S2.9).
    public static let keyGap: CGFloat = 12
    /// Room for the submenu arrow at the right (w−19 … w−10.5).
    public static let arrowRoom: CGFloat = 24
}

// MARK: - Rows

/// One drawn row of a menu.
@MainActor
struct MenuRow {
    let item: NSMenuItem
    let y: CGFloat
    let height: CGFloat
    var isChoosable: Bool { !item.isSeparatorItem && item.isEnabled }
}

// MARK: - Where menus are shown

/// A menu on screen: its surface asks the tracker to draw and passes it the
/// pointer and keys.
@_spi(Otorongo)
@MainActor
public protocol MenuSurface: AnyObject {
    func setNeedsDisplay()
    func close()
}

/// Where a menu opens: beside a rectangle in a window (base coordinates,
/// bottom-left origin), or beside a row of an open menu (the parent's
/// top-left coordinates).
@_spi(Otorongo)
public enum MenuAnchor {
    case window(NSWindow, NSRect)
    case submenu(parent: MenuTracker, row: CGRect)
}

/// Shows menus. A window backend provider that can show them conforms.
@_spi(Otorongo)
@MainActor
public protocol MenuSurfaceProvider: AnyObject {
    func openMenu(_ tracker: MenuTracker, size: NSSize, anchor: MenuAnchor) -> (any MenuSurface)?
}

// MARK: - The tracker

/// One open menu: what it shows, which row is highlighted, its open
/// submenu, and where its keys go.
@_spi(Otorongo)
@MainActor
public final class MenuTracker {
    public let menu: NSMenu
    /// The item drawn with a check mark (a pop-up button's selection).
    public let checked: NSMenuItem?
    let rows: [MenuRow]
    public private(set) var highlighted: Int?
    public private(set) weak var parent: MenuTracker?
    public private(set) var child: MenuTracker?
    private var childRow: Int?
    private var keysInChild = false
    var surface: (any MenuSurface)?
    /// Told once, with the chosen item or nil (dismissed), when the chain ends.
    var onEnd: ((NSMenuItem?) -> Void)?
    /// Told of a ← (-1) or → (1) that moves nowhere in the chain, on the
    /// first menu: what takes a menu bar to the neighbouring menu.
    public var onSideways: ((_ direction: Int) -> Void)?
    public private(set) var isOpen = true

    init(menu: NSMenu, checked: NSMenuItem?) {
        self.menu = menu
        self.checked = checked
        menu._willShow()
        var y = MenuMetrics.padding
        var rows: [MenuRow] = []
        for i in menu.items where !i.isHidden {
            let h = i.isSeparatorItem ? MenuMetrics.separatorHeight : MenuMetrics.itemHeight
            rows.append(MenuRow(item: i, y: y, height: h))
            y += h
        }
        self.rows = rows
    }

    // MARK: Geometry

    /// Room for pictures, when any row has one.
    private var imageRoom: CGFloat { rows.contains { $0.item.image != nil } ? MenuMetrics.imageRoom : 0 }

    public var size: NSSize {
        let h = (rows.last.map { $0.y + $0.height } ?? MenuMetrics.padding) + MenuMetrics.padding
        let fonts = Appearance.fonts(.interface)
        func width(_ s: String) -> CGFloat {
            s.isEmpty ? 0 : Shaper.shape(s, size: MenuMetrics.fontSize, fonts: fonts).width
        }
        let real = rows.filter { !$0.item.isSeparatorItem }
        let title = real.map { width($0.item.title) }.max() ?? 0
        let key = real.map { width(Self.keyText($0.item)) }.max() ?? 0
        let arrow = real.contains { $0.item.hasSubmenu } ? MenuMetrics.arrowRoom : 0
        let keyCol = key > 0 ? MenuMetrics.keyGap + key + MenuMetrics.keyRightInset : 0
        let w = MenuMetrics.titleX + imageRoom + title + max(keyCol, arrow, MenuMetrics.keyRightInset)
        return NSSize(width: w.rounded(.up), height: h)
    }

    /// The choosable row under `y` (top-left coordinates), if any.
    func row(atY y: CGFloat) -> Int? {
        for (i, r) in rows.enumerated() where y >= r.y && y < r.y + r.height {
            return r.isChoosable ? i : nil
        }
        return nil
    }

    /// The next choosable row from `from` in `step`'s direction, wrapping;
    /// separators and disabled rows are skipped, as Jaguar skips them.
    func step(from: Int?, by step: Int) -> Int? {
        let n = rows.count
        guard n > 0 else { return nil }
        var i = from ?? (step > 0 ? -1 : n)
        for _ in 0..<n {
            i = ((i + step) % n + n) % n
            if rows[i].isChoosable { return i }
        }
        return nil
    }

    /// The key equivalent as Jaguar shows it: ⌃⌥⇧⌘ then the key.
    static func keyText(_ item: NSMenuItem) -> String {
        guard !item.keyEquivalent.isEmpty, let press = NSMenuItem.KeyPress(item: item) else { return "" }
        var s = ""
        if press.modifiers.contains(.control) { s += "\u{2303}" }
        if press.modifiers.contains(.option) { s += "\u{2325}" }
        if press.modifiers.contains(.shift) { s += "\u{21E7}" }
        if press.modifiers.contains(.command) { s += "\u{2318}" }
        switch press.key.unicodeScalars.first.map({ Int($0.value) }) ?? 0 {
        case NSCarriageReturnCharacter: s += "\u{21A9}"
        case NSEnterCharacter: s += "\u{2324}"
        case NSBackspaceCharacter, NSDeleteCharacter: s += "\u{232B}"
        case NSDeleteFunctionKey: s += "\u{2326}"
        case 0x1B: s += "\u{238B}"
        case NSTabCharacter: s += "\u{21E5}"
        case NSUpArrowFunctionKey: s += "\u{2191}"
        case NSDownArrowFunctionKey: s += "\u{2193}"
        case NSLeftArrowFunctionKey: s += "\u{2190}"
        case NSRightArrowFunctionKey: s += "\u{2192}"
        default: s += press.key.uppercased()
        }
        return s
    }

    // MARK: Drawing

    /// Draw the menu into `c`, whose user space is the menu's own, y up,
    /// `size` points.
    public func draw(in c: CGContext, size: NSSize) {
        let w = size.width, h = size.height
        func flipped(_ r: CGRect) -> CGRect { Art.flipped(r, height: h) }
        try? Appearance.drawPart("menu", in: CGRect(x: 0, y: 0, width: w, height: h), context: c)
        let fonts = Appearance.fonts(.interface)
        let text = Appearance.theme.color("menuText") ?? CGColor(gray: 0, alpha: 1)
        let onHighlight = Appearance.theme.color("menuTextOnHighlight") ?? CGColor(gray: 1, alpha: 1)
        // No reference shows a disabled item: Jaguar's grey, about half
        // black (REFERENCE-SCREENS §5; unverified).
        let disabled = CGColor(gray: 0.5, alpha: 1)
        for (i, r) in rows.enumerated() {
            let line = CGRect(x: 0, y: r.y, width: w, height: r.height)
            if r.item.isSeparatorItem {
                try? Appearance.drawPart("menu.separator", in: flipped(line), context: c)
                continue
            }
            let color: CGColor
            if i == highlighted {
                try? Appearance.drawPart("menu.highlight", in: flipped(line), context: c)
                color = onHighlight
            } else {
                color = r.isChoosable ? text : disabled
            }
            let mark = r.item === checked || r.item.state == .on ? "menu.check"
                : r.item.state == .mixed ? "menu.mixed" : nil
            if let mark {
                try? Appearance.drawPart(mark, state: PartState(colors: ["color": color]),
                                         in: flipped(line), context: c)
            }
            let baseline = h - (r.y + MenuMetrics.baseline)
            c.setFillColor(color)
            let title = Shaper.shape(r.item.title, size: MenuMetrics.fontSize, fonts: fonts)
            c.draw(title, at: CGPoint(x: MenuMetrics.titleX + imageRoom, y: baseline))
            if let image = r.item.image, image.size.width > 0, image.size.height > 0 {
                let fit = min(1, 16 / image.size.width, 16 / image.size.height)
                let side = NSSize(width: image.size.width * fit, height: image.size.height * fit)
                let box = flipped(CGRect(x: MenuMetrics.titleX + (16 - side.width) / 2,
                                         y: r.y + (r.height - side.height) / 2,
                                         width: side.width, height: side.height))
                let previous = NSGraphicsContext.current
                NSGraphicsContext.current = NSGraphicsContext(cgContext: c, flipped: false)
                image.draw(in: box, from: .zero, operation: .sourceOver, fraction: r.isChoosable ? 1 : 0.5)
                NSGraphicsContext.current = previous
            }
            let keys = Self.keyText(r.item)
            if !keys.isEmpty {
                let run = Shaper.shape(keys, size: MenuMetrics.fontSize, fonts: fonts)
                c.draw(run, at: CGPoint(x: w - MenuMetrics.keyRightInset - run.width, y: baseline))
            }
            if r.item.hasSubmenu {
                try? Appearance.drawPart("menu.submenu", state: PartState(colors: ["color": color]),
                                         in: flipped(line), context: c)
            }
        }
        try? Appearance.drawPart("menu.frame", in: CGRect(x: 0, y: 0, width: w, height: h), context: c)
    }

    // MARK: Changes

    /// The items' titles, marks or enablement changed while the menu is
    /// open: draw it again, and let go of a row that can no longer be
    /// chosen. The rows themselves are those it opened with, and its size.
    public func itemsChanged() {
        if let i = childRow, !rows[i].isChoosable { closeChild() }
        if let i = highlighted, !rows[i].isChoosable { highlighted = nil }
        surface?.setNeedsDisplay()
        child?.itemsChanged()
    }

    // MARK: Pointer

    /// The pointer moved to (`x`, `y`) in this menu (top-left coordinates):
    /// the keys follow it, the row under it is highlighted, and a submenu
    /// row opens its submenu.
    public func pointerMoved(x: CGFloat, y: CGFloat) {
        parent?.keysInChild = true
        keysInChild = false
        let idx = row(atY: y)
        if idx != highlighted {
            highlighted = idx
            surface?.setNeedsDisplay()
        }
        if let i = idx, rows[i].item.hasSubmenu {
            if i != childRow { openChild(i) }
        } else {
            closeChild()
        }
    }

    /// The pointer left the menu: nothing is highlighted, but an open
    /// submenu stays (the pointer is probably on its way there).
    public func pointerExited() {
        guard highlighted != nil, child == nil else { return }
        highlighted = nil
        surface?.setNeedsDisplay()
    }

    /// A button went up or down over the menu. Choose on release over a
    /// row, as Jaguar does (click to open, then click to choose); a submenu
    /// row chooses nothing.
    public func pointerButton(pressed: Bool) {
        guard !pressed, let i = highlighted, rows[i].isChoosable, !rows[i].item.hasSubmenu else { return }
        choose(rows[i].item)
    }

    /// A click outside every menu of the chain: dismiss it.
    public func clickedOutside() { root.end(nil) }

    // MARK: Keys

    /// The menu that has the keyboard: the deepest one the person moved into.
    public var keyMenu: MenuTracker {
        if keysInChild, let c = child { return c.keyMenu }
        return self
    }

    /// A key while the menu is open (Cocoa's characters). True if used.
    @discardableResult
    public func keyDown(_ event: NSEvent) -> Bool {
        guard let chars = event.charactersIgnoringModifiers, let first = chars.unicodeScalars.first else { return false }
        return key(Int(first.value))
    }

    @discardableResult
    func key(_ k: Int) -> Bool {
        if keysInChild, let c = child { return c.key(k) }
        let onSubmenuRow = highlighted.map { rows[$0].item.hasSubmenu && rows[$0].isChoosable } ?? false
        let into = k == NSRightArrowFunctionKey || k == NSCarriageReturnCharacter || k == NSEnterCharacter || k == 0x20
        if into, onSubmenuRow, let i = highlighted {
            if i == childRow, let c = child {
                keysInChild = true
                c.moveHighlight(1)
            } else {
                openChild(i, highlightFirst: true)
            }
            return true
        }
        if k == NSLeftArrowFunctionKey, let p = parent {
            p.closeChild()
            return true
        }
        if k == NSRightArrowFunctionKey, parent != nil { return true }
        // Here an arrow has nowhere to go in this chain.
        if k == NSLeftArrowFunctionKey || k == NSRightArrowFunctionKey, parent == nil, let sideways = onSideways {
            sideways(k == NSLeftArrowFunctionKey ? -1 : 1)
            return true
        }
        switch k {
        case NSUpArrowFunctionKey: moveHighlight(-1); return true
        case NSDownArrowFunctionKey: moveHighlight(1); return true
        case NSCarriageReturnCharacter, NSEnterCharacter, 0x20:
            if let i = highlighted, rows[i].isChoosable { choose(rows[i].item) }
            return true
        case 0x1B:
            root.end(nil)
            return true
        default:
            return false
        }
    }

    /// Move the highlight by `d` rows, from the checked item when nothing is
    /// highlighted (so a pop-up button's arrows start at its value).
    func moveHighlight(_ d: Int) {
        let start = highlighted ?? checked.flatMap { c in rows.firstIndex { $0.item === c } }
        guard let next = step(from: start, by: d) else { return }
        highlighted = next
        surface?.setNeedsDisplay()
    }

    // MARK: Submenus

    @discardableResult
    func openChild(_ i: Int, highlightFirst: Bool = false) -> Bool {
        closeChild()
        guard let sub = rows[i].item.submenu else { return false }
        let c = MenuTracker(menu: sub, checked: nil)
        c.parent = self
        child = c
        childRow = i
        let row = CGRect(x: 0, y: rows[i].y, width: size.width, height: rows[i].height)
        c.surface = MenuTracking.provider?.openMenu(c, size: c.size, anchor: .submenu(parent: self, row: row))
        if highlightFirst {
            keysInChild = true
            c.moveHighlight(1)
        }
        return true
    }

    /// Close the submenu, and any it opened, deepest first (xdg-shell
    /// requires popups to go children first).
    func closeChild() {
        guard let c = child else { return }
        c.closeChild()
        c.isOpen = false
        c.surface?.close()
        c.surface = nil
        c.menu._didClose()
        child = nil
        childRow = nil
        keysInChild = false
    }

    // MARK: Ending

    private var root: MenuTracker {
        var r = self
        while let p = r.parent { r = p }
        return r
    }

    private func choose(_ item: NSMenuItem) { root.end(item) }

    /// End the whole chain with `item` chosen, or nil.
    func end(_ item: NSMenuItem?) {
        guard isOpen else { return }
        closeChild()
        isOpen = false
        surface?.close()
        surface = nil
        menu._didClose()
        let done = onEnd
        onEnd = nil
        done?(item)
    }
}

// MARK: - Running a menu

/// Opening a menu and waiting for its end.
@_spi(Otorongo)
@MainActor
public enum MenuTracking {
    /// Who shows menus: the window backend provider when it can, else
    /// nothing (menus can't open; key equivalents still work).
    static var provider: (any MenuSurfaceProvider)? {
        NSApplication.shared._backend as? any MenuSurfaceProvider
    }

    /// The menu open now, if any (one chain at a time, as in Cocoa).
    public private(set) static var current: MenuTracker?

    /// Open `menu` beside `anchor` in `window` without waiting. `done` is
    /// told the chosen item (its action already sent) or nil.
    @discardableResult
    public static func begin(_ menu: NSMenu, in window: NSWindow, anchor: NSRect, checked: NSMenuItem?,
                             done: @escaping (NSMenuItem?) -> Void = { _ in }) -> MenuTracker? {
        current?.end(nil)
        let t = MenuTracker(menu: menu, checked: checked)
        guard let surface = provider?.openMenu(t, size: t.size, anchor: .window(window, anchor)) else {
            t.menu._didClose()          // it was told it would open
            return nil
        }
        t.surface = surface
        current = t
        t.onEnd = { item in
            if current === t { current = nil }
            if let item, let action = item.action {
                NSApplication.shared.sendAction(action, to: item.target, from: item)
            }
            done(item)
        }
        return t
    }

    /// Open `menu` and run the loop until it ends (Cocoa's menus track
    /// modally). Returns the chosen item, its action already sent.
    @discardableResult
    public static func run(_ menu: NSMenu, in window: NSWindow, anchor: NSRect, checked: NSMenuItem?) -> NSMenuItem? {
        var chosen: NSMenuItem?
        guard let t = begin(menu, in: window, anchor: anchor, checked: checked, done: { chosen = $0 }) else { return nil }
        while t.isOpen {
            NSApplication.shared._turnLoop(before: Date().addingTimeInterval(0.05))
        }
        return chosen
    }
}

// MARK: - Offscreen

/// Menus drawn into bitmaps (tests, headless rendering): each open menu is
/// kept with its image and where it was anchored.
@_spi(Otorongo)
@MainActor
public final class OffscreenMenuSurface: MenuSurface {
    public let tracker: MenuTracker
    public let size: NSSize
    public let anchor: MenuAnchor
    public private(set) var image: CGImage?
    public private(set) var isClosed = false
    let scale: CGFloat

    init(tracker: MenuTracker, size: NSSize, anchor: MenuAnchor, scale: CGFloat) {
        self.tracker = tracker; self.size = size; self.anchor = anchor; self.scale = scale
        setNeedsDisplay()
    }

    public func setNeedsDisplay() {
        guard !isClosed else { return }
        let c = Art.canvas(Int((size.width * scale).rounded(.up)), Int((size.height * scale).rounded(.up)))
        c.scaleBy(x: scale, y: scale)
        tracker.draw(in: c, size: size)
        image = c.makeImage()
    }

    public func close() { isClosed = true }

    /// Every menu surface opened offscreen, newest last (tests).
    public static var opened: [OffscreenMenuSurface] = []
}

extension OffscreenBackendProvider: MenuSurfaceProvider {
    public func openMenu(_ tracker: MenuTracker, size: NSSize, anchor: MenuAnchor) -> (any MenuSurface)? {
        let s = OffscreenMenuSurface(tracker: tracker, size: size, anchor: anchor,
                                     scale: screens.first?.backingScaleFactor ?? 1)
        OffscreenMenuSurface.opened.append(s)
        return s
    }
}
