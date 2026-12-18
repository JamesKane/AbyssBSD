// SPDX-License-Identifier: BSD-2-Clause
//
// An application's menus, as MenuWire describes them, mirrored into NSMenus
// for MenuTracker to show (PHASE4 S2.3): the inverse of AppKit's
// MenuExport. Items have no action; each carries its verb, which the bar
// sends back to the application. The mirrors don't auto-enable: enablement
// and marks are what the application last said.

@_spi(Otorongo) import AppKit
@_spi(Otorongo) import CoreGraphics
@_spi(Otorongo) import OtoIPC

@MainActor
enum MenuMirror {
    /// The verb a mirrored item sends back; nil for a separator or a submenu.
    static func verb(of item: NSMenuItem) -> String? { item.representedObject as? String }

    static func make(_ model: Menu, _ enablement: [String: Enablement]) -> NSMenu {
        let menu = NSMenu(title: model.title)
        menu.autoenablesItems = false
        for item in model.items {
            switch item {
            case .separator:
                menu.addItem(NSMenuItem.separator())
            case .submenu(let sub):
                let i = NSMenuItem(title: sub.title, action: nil, keyEquivalent: "")
                i.submenu = make(sub, enablement)
                menu.addItem(i)
            case .command(let c):
                let i = NSMenuItem(title: c.title, action: nil, keyEquivalent: "")
                i.representedObject = c.verb
                set(i, to: c, enablement[c.verb])
                menu.addItem(i)
            }
        }
        return menu
    }

    /// Whether `menu` has `model`'s rows: the same commands, separators and
    /// submenus in the same places, whatever their titles say now.
    static func matches(_ menu: NSMenu, _ model: Menu) -> Bool {
        guard menu.items.count == model.items.count else { return false }
        return zip(menu.items, model.items).allSatisfy { item, wanted in
            switch wanted {
            case .separator: item.isSeparatorItem
            case .submenu(let sub): item.submenu.map { matches($0, sub) } ?? false
            case .command(let c): !item.hasSubmenu && verb(of: item) == c.verb
            }
        }
    }

    /// Bring a menu that `matches` the model up to it, in place.
    static func update(_ menu: NSMenu, to model: Menu, _ enablement: [String: Enablement]) {
        if menu.title != model.title { menu.title = model.title }
        for (item, wanted) in zip(menu.items, model.items) {
            switch wanted {
            case .separator:
                break
            case .submenu(let sub):
                item.title = sub.title
                if let m = item.submenu { update(m, to: sub, enablement) }
            case .command(let c):
                item.title = c.title
                set(item, to: c, enablement[c.verb])
            }
        }
    }

    /// What a `validate` reply says, put on the items by verb.
    static func apply(_ enablement: [String: Enablement], _ states: [String: Command.State], to menu: NSMenu) {
        for item in menu.items {
            if let sub = item.submenu { apply(enablement, states, to: sub) }
            guard let v = verb(of: item) else { continue }
            if let e = enablement[v] { item.isEnabled = e.isEnabled }
            if let s = states[v] { item.state = controlState(s) }
        }
    }

    private static func set(_ item: NSMenuItem, to command: Command, _ enablement: Enablement?) {
        let (key, modifiers) = keyEquivalent(command.key)
        if item.keyEquivalent != key { item.keyEquivalent = key }
        if item.keyEquivalentModifierMask != modifiers { item.keyEquivalentModifierMask = modifiers }
        item.image = command.image.flatMap(picture)
        item.state = controlState(command.state)
        item.isEnabled = enablement?.isEnabled ?? true
    }

    /// A picture as the application sent it: premultiplied BGRA, already
    /// checked for size by MenuWire.
    private static func picture(_ sent: MenuExtraImage) -> NSImage? {
        guard sent.pixels.count == sent.width * sent.height * 4, sent.scale > 0,
              let c = unsafe CGContext(data: nil, width: sent.width, height: sent.height, bitsPerComponent: 8,
                                bytesPerRow: sent.width * 4, space: CGColorSpace(name: CGColorSpace.sRGB)!,
                                bitmapInfo: CGImageAlphaInfo.premultipliedFirst.rawValue
                                    | CGBitmapInfo.byteOrder32Little.rawValue),
              let data = unsafe c.data else { return nil }
        unsafe sent.pixels.withUnsafeBytes { unsafe data.copyMemory(from: $0.baseAddress!, byteCount: $0.count) }
        guard let image = c.makeImage() else { return nil }
        return NSImage(cgImage: image, size: NSSize(width: CGFloat(sent.width) / CGFloat(sent.scale),
                                                    height: CGFloat(sent.height) / CGFloat(sent.scale)))
    }

    private static func controlState(_ s: Command.State) -> NSControlStateValue {
        s == .on ? .on : s == .mixed ? .mixed : .off
    }

    /// A MenuWire key as AppKit spells it.
    static func keyEquivalent(_ key: KeyEquivalent?) -> (String, NSEvent.ModifierFlags) {
        guard let key else { return ("", .command) }
        var modifiers: NSEvent.ModifierFlags = []
        if key.modifiers.contains(.command) { modifiers.insert(.command) }
        if key.modifiers.contains(.shift) { modifiers.insert(.shift) }
        if key.modifiers.contains(.option) { modifiers.insert(.option) }
        if key.modifiers.contains(.control) { modifiers.insert(.control) }
        func scalar(_ v: Int) -> String { UnicodeScalar(v).map { String(Character($0)) } ?? "" }
        let character: String = switch key.key {
        case .character(let c): String(c)
        case .backspace: scalar(NSBackspaceCharacter)
        case .forwardDelete: scalar(NSDeleteFunctionKey)
        case .up: scalar(NSUpArrowFunctionKey)
        case .down: scalar(NSDownArrowFunctionKey)
        case .left: scalar(NSLeftArrowFunctionKey)
        case .right: scalar(NSRightArrowFunctionKey)
        case .enter: "\r"
        case .escape: "\u{1B}"
        case .tab: "\t"
        }
        return (character, modifiers)
    }
}
