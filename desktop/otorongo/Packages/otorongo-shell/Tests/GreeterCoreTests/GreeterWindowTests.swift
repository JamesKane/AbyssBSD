// SPDX-License-Identifier: BSD-2-Clause

import Foundation
import Testing
@_spi(Otorongo) import AppKit
@testable import GreeterCore

private struct Refuse: Authenticator {
    func authenticate(user: String, password: String) -> AuthResult { .rejected }
}

/// A left click at `p` (the panel's flipped coordinates) through the window, as the window server delivers it.
@MainActor private func click(_ c: GreeterController, at p: NSPoint) {
    let w = c.window
    let at = c.panel.convert(p, to: nil)
    for type in [NSEvent.EventType.leftMouseDown, .leftMouseUp] {
        w.sendEvent(NSEvent.mouseEvent(with: type, location: at, modifierFlags: [], timestamp: 0,
                                       windowNumber: w.windowNumber, context: nil, eventNumber: 0,
                                       clickCount: 1, pressure: 1)!)
    }
}

@MainActor @Suite(.serialized) struct GreeterWindowTests {
    let jim = GreeterUser(name: "jim", fullName: "Jim Midnite", uid: 1001)

    /// The panel has no title bar, but it takes the keyboard and the pointer: a borderless window that could not
    /// become key would drop every click as the one that activates it (found on the X870E, 2026-12-21).
    @Test func aClickOnTheNameChoosesThePerson() {
        _ = NSApplication.shared
        let c = GreeterController(model: GreeterModel(users: [jim], computerName: "x"), authenticator: Refuse())
        c.show()
        defer { c.window.orderOut(nil) }
        #expect(c.window.isKeyWindow)
        click(c, at: NSPoint(x: 300, y: 217))   // the name, beside the picture
        #expect(c.model.screen == .password(jim))
    }
}
