// SPDX-License-Identifier: BSD-2-Clause
//
// Test support: a fresh offscreen backend per test, windows closed after,
// and events made the way a backend makes them.

import Testing
@testable @_spi(Otorongo) import AppKit

@MainActor
func freshApp() -> OffscreenBackendProvider {
    let app = NSApplication.shared
    // Taken off the list too: kept windows (panels) would stay on it.
    for w in app.windows { w.delegate = nil; w.close(); app._unregister(w) }
    app._forgetAboutPanel()
    app.delegate = nil
    let p = OffscreenBackendProvider()
    app._backend = p
    return p
}

@MainActor
func window(_ content: NSSize = NSSize(width: 300, height: 200),
            style: NSWindow.StyleMask = [.titled, .closable, .miniaturizable, .resizable]) -> NSWindow {
    let w = NSWindow(contentRect: NSRect(origin: NSPoint(x: 100, y: 100), size: content), styleMask: style,
                     backing: .buffered, defer: false)
    w.title = "Test"
    return w
}

@MainActor
func mouse(_ type: NSEvent.EventType, _ p: NSPoint, in w: NSWindow, clicks: Int = 1) -> NSEvent {
    NSEvent.mouseEvent(with: type, location: p, modifierFlags: [], timestamp: 0, windowNumber: w.windowNumber,
                       context: nil, eventNumber: 0, clickCount: clicks, pressure: 1)!
}

@MainActor
func key(_ chars: String, _ flags: NSEvent.ModifierFlags = [], in w: NSWindow) -> NSEvent {
    NSEvent.keyEvent(with: .keyDown, location: .zero, modifierFlags: flags, timestamp: 0,
                     windowNumber: w.windowNumber, context: nil, characters: chars,
                     charactersIgnoringModifiers: chars, isARepeat: false, keyCode: 0)!
}

/// Click at `p` (window base coordinates).
@MainActor
func click(_ p: NSPoint, in w: NSWindow, clickCount: Int = 1) {
    NSApp.sendEvent(mouse(.leftMouseDown, p, in: w, clicks: clickCount))
    NSApp.sendEvent(mouse(.leftMouseUp, p, in: w, clicks: clickCount))
}

/// Withdraw the published menus, so that the next main menu is published
/// afresh, in whatever runtime directory is current then. `NSApp` is shared
/// by every test and publishes once.
@MainActor
func withdrawMenus() {
    NSApp.mainMenu = nil
    NSApp._menuExport?.withdraw()
    NSApp._menuExport = nil
}

/// A view that records what reaches it.
@Responder
class Probe: NSView {
    var log: [String] = []
    var name = ""
    var focusable = false
    var firstMouse = false
    var equivalent: String?
    var onCancel: (() -> Void)?

    convenience init(_ name: String, _ frame: NSRect, focusable: Bool = false) {
        self.init(frame: frame)
        self.name = name; self.focusable = focusable
    }

    override var acceptsFirstResponder: Bool { focusable }
    override func acceptsFirstMouse(for event: NSEvent?) -> Bool { firstMouse }
    override func mouseDown(with event: NSEvent) { log.append("down \(name) \(convert(event.locationInWindow, from: nil))") }
    override func mouseUp(with event: NSEvent) { log.append("up \(name)") }
    override func keyDown(with event: NSEvent) { log.append("key \(name)"); super.keyDown(with: event) }
    override func performKeyEquivalent(with event: NSEvent) -> Bool {
        if let e = equivalent, event.charactersIgnoringModifiers == e { log.append("equivalent \(name)"); return true }
        return super.performKeyEquivalent(with: event)
    }
    override func cancelOperation(_ sender: Any?) {
        if let c = onCancel { c() } else { super.cancelOperation(sender) }
    }
    @IBAction func probeAction(_ sender: Any?) { log.append("action \(name)") }
}
