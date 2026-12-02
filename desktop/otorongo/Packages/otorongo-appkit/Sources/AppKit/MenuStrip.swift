// SPDX-License-Identifier: BSD-2-Clause
//
// The in-window menu strip (PHASE4 S6.3, ADR-0004). `otorongo-menu-v1` is a
// probed enhancement: under a compositor that doesn't offer it (anything but
// Otorongo's WindowServer: sway, labwc, Hyprland) no bar shows the
// application's menus, so each document window shows them across its top,
// under the title bar.
//
// Which windows: titled ones that can be main, not panels (an alert, an
// About panel, an inspector) and not the shell's layer surfaces. This AppKit
// has no sheets. The window keeps its content's size and its frame grows
// below its top edge, as it does for a toolbar (NSWindow.swift): the strip is
// a band like the toolbar's, a second view tree beside the content, with
// the toolbar under it. Taking the room from the content instead would
// shrink every window an app laid out for its content size, and the content
// view is the app's to fill.
//
// It is the menu bar's look, from the theme: the `menubar` and
// `menubar.highlight` parts SystemUIServer draws, its height, title font,
// padding and baseline (tokens/menubar.plist). The `menubar` list rounds the
// screen's top corners off in black; here it is drawn wider by that rounding
// on each side and clipped, so no corner shows. There is no reference for a
// strip (Jaguar has none): refcheck/menu-strip-composed.md.
//
// The behaviour is the bar's (MenuBarCore's MenuBarTracker, which AppKit
// can't import: ADR-0007): a press on a title opens its menu and a press on
// it again closes it; while one is open, the pointer reaching another title
// opens that one, button held or not; ← and → go to the neighbours, round
// the ends; Escape and a click away close it. The menus are tracked by
// MenuTracking, as a pop-up button's are, so validation, marks, submenus and
// keys are theirs. The strip also hears the drag and the release of the
// press that opened a menu, and passes them on to the menu where it hangs:
// a compositor need not hand the pointer to a popup while a button is held.

@_spi(Otorongo) import CoreGraphics
@_spi(Otorongo) internal import Appearance
@_spi(Otorongo) internal import OtoText

@MainActor
final class _MenuStripView: NSView {
    /// One title, as drawn.
    struct Title {
        let text: String
        let bold: Bool
        let menu: NSMenu
        /// In the strip's own coordinates.
        let frame: NSRect
    }

    // MARK: Metrics, the bar's (tokens/menubar.plist)

    private static func metric(_ name: String, _ fallback: CGFloat) -> CGFloat {
        Appearance.theme.metric(name).map { CGFloat($0) } ?? fallback
    }
    static var height: CGFloat { metric("menubar.height", 22) }
    static var titleSize: CGFloat { metric("menubar.titleSize", 14) }
    static var titlePadding: CGFloat { metric("menubar.titlePadding", 9) }
    static var titleTrailing: CGFloat { metric("menubar.titleTrailing", 11) }
    static var baseline: CGFloat { metric("menubar.baseline", 16) }
    static var screenCorner: CGFloat { metric("menubar.screenCorner", 6) }

    // MARK: State

    private(set) var titles: [Title] = []
    /// The title whose menu is open; it is drawn highlighted.
    private(set) var openIndex: Int?
    /// The open menu's tracker.
    private(set) var tracker: MenuTracker?
    /// Where the open menu hangs, in window base coordinates: from the
    /// title's bottom-left corner, as the popup is placed (Popup.swift).
    private var menuRect: NSRect?
    /// Counts openings, so that the end of a menu replaced is ignored.
    private var opening = 0

    init(width: CGFloat) {
        super.init(frame: NSRect(x: 0, y: 0, width: width, height: Self.height))
    }

    required init?(coder: NSCoder) { nil }

    /// Every press is taken, as the bar's are; the window comes forward too.
    override func acceptsFirstMouse(for event: NSEvent?) -> Bool { true }

    /// Drawn as active: its window is the main or key one, and the
    /// application is in front.
    var isActive: Bool {
        guard let w = window else { return false }
        return (w.isKeyWindow || w.isMainWindow) && NSApplication.shared.isActive
    }

    // MARK: Titles

    /// The menus as the bar shows them (the same choice as MenuExport's):
    /// each visible top item with a submenu, the first under the
    /// application's name.
    static func menus(of main: NSMenu?) -> [(title: String, menu: NSMenu)] {
        var out: [(String, NSMenu)] = []
        for top in main?.items ?? [] where !top.isHidden {
            guard let sub = top.submenu else { continue }
            out.append((sub.title.isEmpty ? top.title : sub.title, sub))
        }
        return out
    }

    static var applicationName: String {
        _applicationName ?? (Bundle.main.object(forInfoDictionaryKey: "CFBundleName") as? String)
            ?? ProcessInfo.processInfo.processName
    }
    /// Another name in place of the bundle's (tests, whose process name is
    /// the test runner's).
    static var _applicationName: String?

    /// Read the main menu again. An open menu stays open while it is still
    /// one of the titles, and closes if not. Cheap when nothing a title shows
    /// changed: it is called for every item's change, while a menu
    /// validates its items as it opens too.
    func reload() {
        let menus = Self.menus(of: NSApplication.shared.mainMenu)
        let texts = menus.enumerated().map { $0.offset == 0 ? Self.applicationName : $0.element.title }
        let same = texts.count == titles.count
            && zip(titles, zip(texts, menus)).allSatisfy { $0.text == $1.0 && $0.menu === $1.1.menu }
        if !same {
            var x: CGFloat = 0
            titles = zip(texts, menus).enumerated().map { i, pair in
                let width = (Self.width(of: pair.0, bold: i == 0) + Self.titlePadding + Self.titleTrailing).rounded()
                defer { x += width }
                return Title(text: pair.0, bold: i == 0, menu: pair.1.menu,
                             frame: NSRect(x: x, y: 0, width: width, height: Self.height))
            }
            needsDisplay = true
        }
        if let t = tracker {
            if let i = titles.firstIndex(where: { $0.menu === t.menu }) {
                if i != openIndex { openIndex = i; needsDisplay = true }
                t.itemsChanged()
            } else {
                close()
            }
        }
    }

    static func width(of text: String, bold: Bool) -> CGFloat {
        Shaper.shape(text, size: titleSize, fonts: Appearance.fonts(.chrome, bold: bold)).width
    }

    private func title(at windowPoint: NSPoint) -> Int? {
        let p = convert(windowPoint, from: nil)
        guard bounds.contains(p) else { return nil }
        return titles.firstIndex { $0.frame.contains(p) }
    }

    // MARK: Pointer

    /// What the window does with a press while a menu of the strip is open:
    /// one away from the strip and the menu closes it, and goes no further.
    /// True when the press was taken so.
    func pressAway(at windowPoint: NSPoint) -> Bool {
        guard tracker != nil else { return false }
        if bounds.contains(convert(windowPoint, from: nil)) { return false }
        if menuRect?.contains(windowPoint) == true { return false }
        close()
        return true
    }

    override func mouseDown(with event: NSEvent) {
        let p = event.locationInWindow
        if let r = menuRect, r.contains(p) { return forward(p, release: false) }
        guard NSApplication.shared.modalWindow == nil, let i = title(at: p) else { return close() }
        if i == openIndex { return close() }
        open(i)
    }

    override func mouseDragged(with event: NSEvent) { pointerMoved(event.locationInWindow) }

    override func mouseUp(with event: NSEvent) {
        let p = event.locationInWindow
        guard tracker != nil else { return }
        if let r = menuRect, r.contains(p) { return forward(p, release: true) }
        // Released on the strip: the menu stays open, to be pointed at
        // (click, then point). Anywhere else, the press-drag ends with
        // nothing chosen.
        if !bounds.contains(convert(p, from: nil)) { close() }
    }

    /// The pointer moved, the button held or not (the window passes on a
    /// move while a menu is open).
    func pointerMoved(_ p: NSPoint) {
        guard tracker != nil else { return }
        if let r = menuRect, r.contains(p) { return forward(p, release: false) }
        tracker?.pointerExited()
        guard let i = title(at: p), i != openIndex else { return }
        open(i)
    }

    /// A point over the open menu, in its own top-left coordinates.
    private func forward(_ p: NSPoint, release: Bool) {
        guard let t = tracker, let r = menuRect else { return }
        t.pointerMoved(x: p.x - r.minX, y: r.maxY - p.y)
        if release { t.pointerButton(pressed: false) }
    }

    // MARK: Opening and closing

    func close() { tracker?.clickedOutside() }

    private func open(_ i: Int) {
        let title = titles[i]
        guard !title.menu.items.isEmpty, let window else { return }
        opening += 1
        let this = opening
        let anchor = convert(title.frame, to: nil)
        let t = MenuTracking.begin(title.menu, in: window, anchor: anchor, checked: nil) { [weak self] _ in
            guard let self, this == self.opening else { return }
            self.forget()
        }
        guard let t else { return forget() }
        tracker = t
        openIndex = i
        let size = t.size
        menuRect = NSRect(x: anchor.minX, y: anchor.minY - size.height, width: size.width, height: size.height)
        t.onSideways = { [weak self] direction in self?.walk(direction) }
        needsDisplay = true
    }

    private func forget() {
        tracker = nil
        menuRect = nil
        if openIndex != nil { openIndex = nil; needsDisplay = true }
    }

    private func walk(_ direction: Int) {
        guard let from = openIndex else { return }
        let n = titles.count
        for step in 1..<max(n, 1) {
            let i = ((from + direction * step) % n + n) % n
            if !titles[i].menu.items.isEmpty { return open(i) }
        }
    }

    // MARK: Drawing

    override func draw(_ dirtyRect: NSRect) {
        guard let c = NSGraphicsContext.current?.cgContext else { return }
        let h = Self.height, corner = Self.screenCorner
        try? Appearance.drawPart("menubar", in: CGRect(x: -corner, y: 0, width: bounds.width + 2 * corner, height: h),
                                 context: c)
        let active = isActive && NSApplication.shared.modalWindow == nil
        let text = (active ? Appearance.theme.color("menuBarText") : Appearance.theme.color("menubar.inactiveText"))
            ?? CGColor(gray: active ? 0 : 0.5, alpha: 1)
        let onHighlight = Appearance.theme.color("menuTextOnHighlight") ?? CGColor(gray: 1, alpha: 1)
        for (i, title) in titles.enumerated() {
            let open = openIndex == i
            if open { try? Appearance.drawPart("menubar.highlight", in: title.frame, context: c) }
            let run = Shaper.shape(title.text, size: Self.titleSize, fonts: Appearance.fonts(.chrome, bold: title.bold))
            c.setFillColor(open ? onHighlight : text)
            c.draw(run, at: CGPoint(x: title.frame.minX + Self.titlePadding, y: h - Self.baseline))
        }
    }
}
