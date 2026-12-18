// SPDX-License-Identifier: BSD-2-Clause
//
// oto-servicessmoke: a requestor in a real session (PHASE5 T6). It opens a
// window with a text view, selects its text, fills its Services menu from the
// session's `lsd`, and chooses "TextEdit/New Window Containing Selection" as
// a menu bar would: the item's action, sent. Exit 0 when the service said it
// was done. Run by tools/smoke/services.sh; a development tool.

@_spi(Otorongo) import AppKit
import Foundation

let marker = CommandLine.arguments.dropFirst().first ?? "services round trip"
// The item to choose: its title, without the provider's name (default: TextEdit's service).
let itemTitle = ProcessInfo.processInfo.environment["OTO_SERVICE_ITEM"] ?? "New Window Containing Selection"

MainActor.assumeIsolated {
    let app = NSApplication.shared
    let window = NSWindow(contentRect: NSRect(x: 40, y: 40, width: 320, height: 160),
                          styleMask: [.titled, .closable], backing: .buffered, defer: false)
    let text = NSTextView(frame: NSRect(x: 0, y: 0, width: 320, height: 160))
    text.string = marker
    window.contentView?.addSubview(text)
    window.makeKeyAndOrderFront(nil)
    _ = window.makeFirstResponder(text)
    text.selectedRange = NSRange(location: 0, length: (marker as NSString).length)

    let menu = NSMenu(title: "Services")
    app.servicesMenu = menu
    app._servicesMenuWillOpen()
    @MainActor func find(_ title: String, in menu: NSMenu) -> NSMenuItem? {
        for item in menu.items {
            if item.title == title, item.submenu == nil { return item }
            if let sub = item.submenu, let found = find(title, in: sub) { return found }
        }
        return nil
    }
    guard let item = find(itemTitle, in: menu) else {
        print("FAIL the Services menu has no such item: \(menu.items.map(\.title))")
        exit(1)
    }
    guard item.isEnabled else { print("FAIL the item is disabled"); exit(1) }
    guard let action = item.action, app.sendAction(action, to: item.target, from: item) else {
        print("FAIL the item has no action to send"); exit(1)
    }
    if let why = app._lastServiceError { print("FAIL \(why)"); exit(1) }
    // A service that returns text has replaced the selection by now.
    print("ok: the service ran; text is \"\(text.string)\"")
}
