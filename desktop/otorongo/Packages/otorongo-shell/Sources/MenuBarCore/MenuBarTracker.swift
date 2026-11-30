// SPDX-License-Identifier: BSD-2-Clause
//
// The menu bar's tracking, above MenuTracker (PHASE4 S2.3): which title's
// menu is open, and how the pointer and the arrow keys move between titles.
// Where the titles are is the caller's to say.
//
// A press on a title opens its menu, and a press on that title again closes
// it. While a menu is open, the pointer reaching another title opens that
// one, button held or not (press-drag-release and click-then-point), and ←
// and → go to the neighbour, round the ends. That Jaguar's arrows go round,
// and open a menu with nothing highlighted, is unverified.

@_spi(Otorongo) import AppKit

@MainActor
package final class MenuBarTracker {
    package struct Title {
        package var menu: NSMenu
        /// Where the title is, in the bar window's base coordinates.
        package var frame: NSRect
        package init(menu: NSMenu, frame: NSRect) { self.menu = menu; self.frame = frame }
    }

    private unowned let window: NSWindow
    package private(set) var titles: [Title] = []
    /// The title whose menu is open (the bar draws it highlighted).
    package private(set) var openIndex: Int?
    /// The open menu's own tracker.
    package private(set) var tracker: MenuTracker?
    private var openMenu: NSMenu?
    /// Counts openings, so that the end of a menu replaced is ignored.
    private var opening = 0

    /// A menu has opened: time to ask what in it can be chosen.
    package var onOpen: ((NSMenu) -> Void)?
    /// The menu that `onOpen` was told of has been put away.
    package var onClose: ((NSMenu) -> Void)?
    /// The menu `onOpen` was last told of; it stands for the one open now
    /// even after that one's rows have changed.
    private var announced: NSMenu?
    /// A title with no rows was pressed.
    package var onPress: ((NSMenu) -> Void)?
    /// The person chose an item; the menus have closed.
    package var onChoose: ((NSMenuItem) -> Void)?
    /// `openIndex` changed.
    package var onOpenChange: (() -> Void)?

    package init(window: NSWindow) { self.window = window }

    /// The bar's titles, left to right. An open menu stays open if it is
    /// still one of them, and closes if not: another application came to the
    /// front, or its rows changed.
    package func setTitles(_ new: [Title]) {
        let was = titles
        titles = new
        guard let openMenu else { return }
        if let i = titles.firstIndex(where: { $0.menu === openMenu }) {
            if openIndex != i { openIndex = i; onOpenChange?() }
        } else if let openIndex, openIndex < was.count, openIndex < titles.count,
                  !openMenu.title.isEmpty, titles[openIndex].menu.title == openMenu.title,
                  !titles[openIndex].menu.items.isEmpty {
            // The same menu with other rows (one filled as it opened): it
            // is shown anew, and the application isn't told again.
            open(openIndex, announcing: false)
        } else {
            close()
        }
    }

    package func title(at point: NSPoint) -> Int? {
        titles.firstIndex { $0.frame.contains(point) }
    }

    /// The button went down on the bar.
    package func pointerDown(at point: NSPoint) {
        guard let i = title(at: point) else { return close() }
        if i == openIndex { return close() }
        if titles[i].menu.items.isEmpty {
            close()
            onPress?(titles[i].menu)
        } else {
            open(i)
        }
    }

    /// The pointer moved over the bar, button held or not.
    package func pointerMoved(to point: NSPoint) {
        guard let openIndex, let i = title(at: point), i != openIndex else { return }
        open(i)
    }

    /// The open menu's items changed (a late validation, a new title).
    package func itemsChanged() { tracker?.itemsChanged() }

    package func close() { tracker?.clickedOutside() }

    private func open(_ i: Int, announcing: Bool = true) {
        let title = titles[i]
        // Nothing to show yet: an application that hasn't described itself.
        guard !title.menu.items.isEmpty else { return }
        opening += 1
        let this = opening
        let t = MenuTracking.begin(title.menu, in: window, anchor: title.frame, checked: nil) { [weak self] item in
            guard let self, this == self.opening else { return }
            self.forget()
            if let item { self.onChoose?(item) }
        }
        guard let t else { return forget() }
        tracker = t
        openMenu = title.menu
        openIndex = i
        t.onSideways = { [weak self] direction in self?.walk(direction) }
        onOpenChange?()
        if announcing {
            putAway()
            announced = title.menu
            onOpen?(title.menu)
        }
    }

    private func putAway() {
        if let announced { onClose?(announced) }
        announced = nil
    }

    private func forget() {
        putAway()
        tracker = nil
        openMenu = nil
        if openIndex != nil { openIndex = nil; onOpenChange?() }
    }

    private func walk(_ direction: Int) {
        guard let from = openIndex else { return }
        let n = titles.count
        for step in 1..<max(n, 1) {
            let i = ((from + direction * step) % n + n) % n
            if !titles[i].menu.items.isEmpty { return open(i) }
        }
    }
}
