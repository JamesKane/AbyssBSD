// SPDX-License-Identifier: BSD-2-Clause
//
// Sheets and drawers (otorongo-window-v1, PHASE5 T3): the WindowServer keeps
// a window hanging from another where the application said.

import Testing
import Foundation
import CWaylandTestClient
@testable import WindowServerCore

extension Wlroots {
@Suite struct SheetTests {
    private struct Rig {
        let h: Harness
        let client: OpaquePointer
        let parentWindow: OpaquePointer, sheetWindow: OpaquePointer
        let parent: Toplevel, sheet: Toplevel

        init() throws {
            h = try Harness()
            client = try h.connect()
            _ = h.keyboard
            (parentWindow, parent) = try h.window(client, width: 400, height: 300, title: "Document", app: "org.otorongo.doc",
                                                  decoration: TC_DECORATION_CLIENT)
            (sheetWindow, sheet) = try h.window(client, width: 200, height: 100, title: "Sheet", app: "org.otorongo.doc",
                                                decoration: TC_DECORATION_CLIENT)
        }
    }

    @Test func aSheetHangsCentredUnderTheTopOfItsParent() throws {
        let r = try Rig()
        #expect(tc_window_attach(r.sheetWindow, r.parentWindow, 1, 23))
        #expect(r.h.spin { r.h.compositor.sheetsAttached == 1 })
        #expect(r.sheet.x == r.parent.x + (r.parent.width - r.sheet.width) / 2)
        #expect(r.sheet.y == r.parent.y + 23)
    }

    @Test func aDrawerHangsFromASide() throws {
        let r = try Rig()
        #expect(tc_window_attach(r.sheetWindow, r.parentWindow, 3, 40))
        #expect(r.h.spin { r.h.compositor.sheetsAttached == 1 })
        #expect(r.sheet.x == r.parent.x + r.parent.width && r.sheet.y == r.parent.y + 40)
        tc_window_set_attachment_offset(r.sheetWindow, 60)
        #expect(r.h.spin { r.sheet.y == r.parent.y + 60 })
    }

    @Test func theSheetFollowsItsParentAndStaysInFront() throws {
        let r = try Rig()
        _ = tc_window_attach(r.sheetWindow, r.parentWindow, 1, 23)
        #expect(r.h.spin { r.h.compositor.sheetsAttached == 1 })
        r.parent.x += 50; r.parent.y += 30
        r.h.compositor.relayout(r.parent)
        #expect(r.sheet.y == r.parent.y + 23 && r.sheet.x == r.parent.x + 100)
        r.h.compositor.raise(r.parent)
        let order = r.h.compositor.toplevels
        #expect(order.firstIndex { $0 === r.sheet }! > order.firstIndex { $0 === r.parent }!)
    }

    @Test func aClickOnTheParentGivesTheSheetTheKeyboard() throws {
        let r = try Rig()
        _ = tc_window_attach(r.sheetWindow, r.parentWindow, 1, 23)
        #expect(r.h.spin { r.h.compositor.sheetsAttached == 1 })
        r.h.seat.focus(r.parent)
        #expect(r.h.seat.focused === r.sheet)
        #expect(r.h.compositor.sheet(of: r.parent) === r.sheet)
    }

    @Test func minimisingTheParentTakesTheSheetWithIt() throws {
        let r = try Rig()
        _ = tc_window_attach(r.sheetWindow, r.parentWindow, 1, 23)
        #expect(r.h.spin { r.h.compositor.sheetsAttached == 1 })
        r.h.compositor.setMinimized(r.parent, true)
        #expect(r.sheet.minimized)
        r.h.compositor.setMinimized(r.parent, false)
        #expect(!r.sheet.minimized && r.h.seat.focused === r.sheet)
    }

    @Test func destroyingTheObjectLetsTheWindowGo() throws {
        let r = try Rig()
        _ = tc_window_attach(r.sheetWindow, r.parentWindow, 1, 23)
        #expect(r.h.spin { r.h.compositor.sheetsAttached == 1 })
        tc_window_detach(r.sheetWindow)
        #expect(r.h.spin { r.h.compositor.sheet(of: r.parent) == nil })
        let x = r.sheet.x
        r.parent.x += 40
        r.h.compositor.relayout(r.parent)
        #expect(r.sheet.x == x)
    }

    @Test func aWindowOfAnotherApplicationCannotBeAttached() throws {
        let r = try Rig()
        let other = try r.h.connect()
        let (otherWindow, _) = try r.h.window(other, app: "org.otorongo.other")
        #expect(tc_window_attach(otherWindow, r.parentWindow, 1, 0))   // the request is made...
        r.h.spin(frames: 10)
        #expect(r.h.compositor.sheetsAttached == 0)                      // ...and refused
    }
}
}
