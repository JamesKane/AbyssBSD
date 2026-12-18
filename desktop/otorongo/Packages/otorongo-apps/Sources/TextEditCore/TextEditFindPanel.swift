// SPDX-License-Identifier: BSD-2-Clause
//
// The Find panel: a find field, a replace field and the buttons. It holds
// no search logic. It puts its strings on the find pasteboard (and where the
// Replace commands read theirs), then sends the text view in front the same
// `performFindPanelAction:` the Find menu sends.

@_spi(Otorongo) import AppKit
import Foundation

@MainActor
@Responder
public final class TextEditFindPanel: NSObject {
    public static let shared = TextEditFindPanel()

    public let panel: NSPanel
    public let findField = NSTextField(frame: NSRect(x: 76, y: 108, width: 232, height: 22))
    public let replaceField = NSTextField(frame: NSRect(x: 76, y: 76, width: 232, height: 22))

    private override init() {
        panel = NSPanel(contentRect: NSRect(x: 0, y: 0, width: 324, height: 176),
                        styleMask: [.titled, .closable, .utilityWindow], backing: .buffered, defer: false)
        super.init()
        panel.title = "Find"
        panel.isFloatingPanel = true
        let content = panel.contentView!
        func label(_ text: String, y: CGFloat) {
            let l = NSTextField(frame: NSRect(x: 12, y: y + 3, width: 60, height: 17))
            l.stringValue = text; l.alignment = .right
            l.isEditable = false; l.isSelectable = false; l.isBezeled = false; l.isBordered = false; l.drawsBackground = false
            content.addSubview(l)
        }
        label("Find:", y: 108)
        label("Replace:", y: 76)
        content.addSubview(findField)
        content.addSubview(replaceField)
        func button(_ title: String, _ x: CGFloat, _ y: CGFloat, _ w: CGFloat, _ action: NSFindPanelAction) {
            let b = NSButton(frame: NSRect(x: x, y: y, width: w, height: 32))
            b.title = title; b.bezelStyle = .rounded; b.tag = action.rawValue
            b.target = self; b.action = Selector("press:")
            content.addSubview(b)
        }
        button("Replace All", 8, 36, 96, .replaceAll)
        button("Replace", 106, 36, 76, .replace)
        button("Replace & Find", 184, 36, 128, .replaceAndFind)
        button("Previous", 150, 4, 80, .previous)
        button("Next", 232, 4, 80, .next)
        findField.nextKeyView = replaceField
        replaceField.nextKeyView = findField
        panel.initialFirstResponder = findField
    }

    public func show() {
        // Start with the selection, as Jaguar's does.
        if !NSTextView.findString.isEmpty { findField.stringValue = NSTextView.findString }
        panel.makeKeyAndOrderFront(nil)
        _ = panel.makeFirstResponder(findField)
    }

    /// A button: the strings go where the commands read them, then the action goes to the document's text.
    @IBAction public func press(_ sender: Any?) {
        guard let tag = (sender as? NSControl)?.tag else { return }
        NSTextView.findString = findField.stringValue
        NSTextView.replacementString = replaceField.stringValue
        // A menu item is the sender `performFindPanelAction:` reads its tag from.
        let item = NSMenuItem(title: "", action: nil, keyEquivalent: "")
        item.tag = tag
        _ = NSApplication.shared.sendAction(Selector("performFindPanelAction:"), to: nil, from: item)
    }
}
