// SPDX-License-Identifier: BSD-2-Clause
//
// The menu bar (PHASE4 S2.5): what it shows for the application in front,
// where each title is, and what choosing does. Drawing is MenuBarView's.
//
// Left to right: the system menu, then the front application's menus, the
// first under the application's name in bold. An application with no menus
// has its name alone, and with no application in front the name is "Finder",
// whose menus arrive with it (S5). At the right end, the menu extras
// (ExtraHost).

@_spi(Otorongo) import AppKit
@_spi(Otorongo) import Appearance
@_spi(Otorongo) import CoreGraphics
@_spi(Otorongo) import OtoIPC
@_spi(Otorongo) import OtoText
import WaylandClient

/// The bar's geometry, measured from the 10.2 references `empty` and `full`
/// (Themes/Aqua/METRICS.md, "Menu bar titles").
package enum MenuBarMetrics {
    package static let height: CGFloat = 22
    /// The system menu's title, which holds its mark.
    package static let systemX: CGFloat = 11
    package static let systemWidth: CGFloat = 34
    /// The mark itself, from the title's left and the bar's top.
    package static let markRect = CGRect(x: 9, y: 3, width: 15, height: 16)
    /// Titles touch; each has this much before its text, and a pixel more
    /// after it.
    package static let titlePadding: CGFloat = 9
    package static let titleTrailing: CGFloat = 11
    /// Menu extras, from the right: the room after the last, and either
    /// side of one's text or picture (`empty`: the clock and the volume).
    package static let extrasTrailing: CGFloat = 12
    package static let extraTextPadding: CGFloat = 4
    package static let extraImagePadding: CGFloat = 5
    /// The top of an extra's picture, from the bar's.
    package static let extraImageTop: CGFloat = 2
    package static let fontSize: CGFloat = 14
    /// The text's baseline, from the bar's top.
    package static let baseline: CGFloat = 16
}

@MainActor
package final class MenuBar {
    /// One title, as drawn.
    package struct Item {
        package let text: String
        package let isSystem: Bool
        package let isBold: Bool
        package let menu: NSMenu
        /// In the bar window's base coordinates.
        package let frame: NSRect
        /// A menu extra's picture and its picture on the highlight, with
        /// their sizes in points; nil for a title in words.
        package var picture: Picture?
        package var isExtra = false
    }

    package struct Picture {
        package let image: CGImage
        package let highlighted: CGImage
        package let size: CGSize
    }

    package private(set) var items: [Item] = []
    package let tracker: MenuBarTracker
    /// The titles, or which is open, changed.
    package var onChange: (() -> Void)?
    /// One line for each change of state, for tests and the session log.
    package var trace: ((String) -> Void)?
    /// A choice in the system menu.
    package var onSystemCommand: ((SystemCommand) -> Void)?

    private let calls: any MenuCalls
    private let extras: ExtraHost
    private let system = SystemMenu.make()
    /// The application's name, when it has no menus to open under it.
    private let nameOnly = NSMenu(title: "")
    private var application: AppMenus?
    private var front = ShellFocus(app: 0, appID: "", menuAddress: "")
    private var traced = ""
    private var tracedExtras = ""

    private unowned let window: NSWindow

    package init(window: NSWindow, calls: any MenuCalls, extras: ExtraHost = ExtraHost()) {
        self.window = window
        self.calls = calls
        self.extras = extras
        tracker = MenuBarTracker(window: window)
        tracker.onOpen = { [weak self] menu in
            guard let self else { return }
            if self.application?.menus.contains(where: { $0 === menu }) == true {
                self.application?.show(menu, true)
                self.application?.validate()
            } else {
                self.extras.tell(.opening, menu: menu)
            }
        }
        tracker.onPress = { [weak self] menu in
            if self?.extras.tell(.click, menu: menu) == true { self?.trace?("clicked an extra") }
        }
        tracker.onClose = { [weak self] menu in self?.application?.show(menu, false) }
        tracker.onChoose = { [weak self] item in self?.chose(item) }
        tracker.onOpenChange = { [weak self] in
            guard let self else { return }
            self.trace?(self.tracker.openIndex.map { "open \($0)" } ?? "closed")
            self.onChange?()
        }
        extras.onChange = { [weak self] in
            self?.layOut()
            self?.tracker.itemsChanged()
        }
        layOut()
    }

    /// Another application came to the front, or the front one's menus moved.
    package func follow(_ new: ShellFocus) {
        guard new != front else { return }
        let sameMenus = new.menuAddress == front.menuAddress
        front = new
        if !sameMenus {
            application?.close()
            application = nil
            if !new.menuAddress.isEmpty {
                let menus = AppMenus(address: new.menuAddress, calls: calls)
                application = menus
                menus.onChange = { [weak self] in
                    self?.layOut()
                    self?.tracker.itemsChanged()
                }
                menus.start()
            }
        }
        layOut()
    }

    /// The name in bold: the application's own, or what its id suggests.
    package var applicationName: String {
        if let name = application?.appName, !name.isEmpty { return name }
        guard front.app != 0 else { return "Finder" }
        return Self.name(fromAppID: front.appID)
    }

    /// `org.example.draw` is called "Draw".
    package static func name(fromAppID id: String) -> String {
        let bytes = Array(id.utf8)
        var last = bytes.split(separator: UInt8(ascii: ".")).last.map(Array.init) ?? []
        if let first = last.first, (UInt8(ascii: "a")...UInt8(ascii: "z")).contains(first) { last[0] = first - 32 }
        return last.isEmpty ? "Application" : String(decoding: last, as: UTF8.self)
    }

    /// The extras as items, placed from the right end of the bar.
    private func extraItems() -> [Item] {
        var x = window.frame.width - MenuBarMetrics.extrasTrailing
        var out: [Item] = []
        for extra in extras.extras.reversed() {
            let picture = Self.picture(of: extra.item)
            let width = extra.item.length.map { CGFloat($0) }
                ?? picture.map { $0.size.width + 2 * MenuBarMetrics.extraImagePadding }
                ?? (Self.width(of: extra.item.title, bold: false) + 2 * MenuBarMetrics.extraTextPadding).rounded()
            x -= width
            out.append(Item(text: picture == nil ? extra.item.title : "", isSystem: false, isBold: false,
                            menu: extra.menu,
                            frame: NSRect(x: x, y: 0, width: width, height: MenuBarMetrics.height),
                            picture: picture, isExtra: true))
        }
        return out.reversed()
    }

    private static func picture(of item: MenuExtraItem) -> Picture? {
        func image(_ i: MenuExtraImage) -> CGImage? {
            guard let c = unsafe CGContext(data: nil, width: i.width, height: i.height, bitsPerComponent: 8,
                                    bytesPerRow: i.width * 4, space: CGColorSpace(name: CGColorSpace.sRGB)!,
                                    bitmapInfo: CGImageAlphaInfo.premultipliedFirst.rawValue
                                        | CGBitmapInfo.byteOrder32Little.rawValue),
                  let data = unsafe c.data else { return nil }
            unsafe i.pixels.withUnsafeBytes { raw in
                if let from = raw.baseAddress { unsafe data.copyMemory(from: from, byteCount: raw.count) }
            }
            return c.makeImage()
        }
        guard let i = item.image, let normal = image(i) else { return nil }
        return Picture(image: normal, highlighted: item.highlightedImage.flatMap(image) ?? normal,
                       size: CGSize(width: i.width / i.scale, height: i.height / i.scale))
    }

    /// The bar's width changed: the extras hang from its right end.
    package func resized() { layOut() }

    private func layOut() {
        var out = [Item(text: "", isSystem: true, isBold: false, menu: system,
                        frame: NSRect(x: MenuBarMetrics.systemX, y: 0, width: MenuBarMetrics.systemWidth,
                                      height: MenuBarMetrics.height))]
        var x = MenuBarMetrics.systemX + MenuBarMetrics.systemWidth
        func add(_ text: String, _ menu: NSMenu, bold: Bool) {
            let width = (Self.width(of: text, bold: bold) + MenuBarMetrics.titlePadding
                         + MenuBarMetrics.titleTrailing).rounded()
            out.append(Item(text: text, isSystem: false, isBold: bold, menu: menu,
                            frame: NSRect(x: x, y: 0, width: width, height: MenuBarMetrics.height)))
            x += width
        }
        let menus = application?.menus ?? []
        add(applicationName, menus.first ?? nameOnly, bold: true)
        for menu in menus.dropFirst() { add(menu.title, menu, bold: false) }
        let titles = out.dropFirst().map(\.text)
        let right = extraItems()
        out += right
        items = out
        tracker.setTitles(out.map { MenuBarTracker.Title(menu: $0.menu, frame: $0.frame) })
        let now = "titles " + titles.joined(separator: " | ")
        if now != traced {
            traced = now
            // Where to click each (the smoke's pointer has no eyes); before
            // the titles, which a reader waits for.
            trace?("title-centres " + out.dropFirst().map { String(Int($0.frame.midX)) }.joined(separator: " "))
            trace?(now)
        }
        let extrasNow = "extras " + right.map { $0.picture == nil ? $0.text : "[picture]" }.joined(separator: " | ")
        if extrasNow != tracedExtras {
            // Nothing to say until there has been an extra.
            if !(tracedExtras.isEmpty && right.isEmpty) { trace?(extrasNow) }
            tracedExtras = extrasNow
        }
        onChange?()
    }

    static func width(of text: String, bold: Bool) -> CGFloat {
        Shaper.shape(text, size: MenuBarMetrics.fontSize, fonts: Appearance.fonts(.chrome, bold: bold)).width
    }

    /// A ⌘ key for the front application, which has no window: the menu item
    /// it is the equivalent of is chosen.
    package func keyEquivalent(keysym: UInt32, modifiers: UInt32) {
        guard let item = application?.item(keysym: keysym, modifiers: modifiers) else { return }
        trace?("key chose \(item.title)")
        _ = application?.choose(item)
    }

    private func chose(_ item: NSMenuItem) {
        if let command = SystemMenu.command(of: item) {
            trace?("chose \(command.rawValue)")
            onSystemCommand?(command)
        } else if extras.choose(item) || application?.choose(item) == true {
            trace?("chose \(item.title)")
        }
    }
}
