// SPDX-License-Identifier: BSD-2-Clause
//
// XWayland, opt-in (PHASE6 P6.0d). What needs no X server is tested on its
// own (the opt-in order, `DISPLAY`, which windows get a frame, app ids, who
// Force Quit may kill, which configure requests are granted). One test makes
// a lazy XWayland on a real headless server to see that it is off unless
// asked and that asking costs no process: Xwayland itself starts with the
// first X client, which tools/smoke/xwayland.sh runs for real.

import Foundation
import Testing
import CWlroots
@_spi(Otorongo) @testable import WindowServerCore

#if canImport(Glibc)
import Glibc
#endif

/// In the serialized `Wlroots` suite: two of these make a whole headless server,
/// and wlroots keeps process-wide state, so they must not overlap another
/// session (the whole run crashed in `wlr_buffer_try_from_resource` about
/// half the time when they did).
extension Wlroots {
@Suite struct XWaylandTests {
    // MARK: opt-in

    @Test func xwaylandIsOffUnlessAskedAndTheCommandLineWinsOverTheEnvironmentOverTheDefaults() {
        #expect(!XWindowPolicy.enabled(option: nil, environment: [:], defaults: nil))
        #expect(XWindowPolicy.enabled(option: 1, environment: [:], defaults: nil))
        #expect(!XWindowPolicy.enabled(option: 0, environment: ["OTO_XWAYLAND": "1"], defaults: true))
        #expect(XWindowPolicy.enabled(option: nil, environment: ["OTO_XWAYLAND": "1"], defaults: false))
        #expect(XWindowPolicy.enabled(option: nil, environment: ["OTO_XWAYLAND": "TRUE"], defaults: nil))
        #expect(!XWindowPolicy.enabled(option: nil, environment: ["OTO_XWAYLAND": "0"], defaults: true))
        // Anything but a clear yes is a no, and an unreadable setting is not a yes.
        #expect(!XWindowPolicy.enabled(option: nil, environment: ["OTO_XWAYLAND": "maybe"], defaults: true))
        #expect(!XWindowPolicy.enabled(option: nil, environment: ["OTO_XWAYLAND": ""], defaults: true))
        #expect(XWindowPolicy.enabled(option: nil, environment: [:], defaults: true))
        #expect(!XWindowPolicy.enabled(option: nil, environment: [:], defaults: false))
    }

    @Test func displayIsHandedOnOnlyWhileXWaylandRuns() {
        let base = ["PATH": "/bin", "DISPLAY": ":0"]
        // Off: not even the one the session was started under.
        #expect(XWindowPolicy.childEnvironment(base, display: nil) == ["PATH": "/bin"])
        #expect(XWindowPolicy.childEnvironment(base, display: "") == ["PATH": "/bin"])
        #expect(XWindowPolicy.childEnvironment(base, display: ":7") == ["PATH": "/bin", "DISPLAY": ":7"])
        #expect(XWindowPolicy.childEnvironment(["PATH": "/bin"], display: nil) == ["PATH": "/bin"])
    }

    // MARK: what kind of window

    @Test func ordinaryWindowsAreFramedAndMenusAndTooltipsAreNot() {
        typealias P = XWindowPolicy
        #expect(P.role(overrideRedirect: false, type: P.typeNormal) == .managed(decorated: true))
        #expect(P.role(overrideRedirect: false, type: P.typeDialog) == .managed(decorated: true))
        #expect(P.role(overrideRedirect: false, type: P.typeUtility) == .managed(decorated: true))
        #expect(P.role(overrideRedirect: false, type: P.typeSplash) == .managed(decorated: false))
        for type in [P.typeMenu, P.typeTooltip, P.typeNotification, P.typeDND, P.typeDock, P.typeDesktop] {
            #expect(P.role(overrideRedirect: false, type: type) == .unmanaged)
        }
        // Override-redirect wins over what the window says it is.
        for type in [P.typeNormal, P.typeDialog, P.typeSplash] {
            #expect(P.role(overrideRedirect: true, type: type) == .unmanaged)
        }
        // The C enum and these constants agree.
        #expect(P.typeNormal == Int32(TW_XWT_NORMAL.rawValue) && P.typeDialog == Int32(TW_XWT_DIALOG.rawValue))
        #expect(P.typeUtility == Int32(TW_XWT_UTILITY.rawValue) && P.typeSplash == Int32(TW_XWT_SPLASH.rawValue))
        #expect(P.typeMenu == Int32(TW_XWT_MENU.rawValue) && P.typeTooltip == Int32(TW_XWT_TOOLTIP.rawValue))
        #expect(P.typeNotification == Int32(TW_XWT_NOTIFICATION.rawValue) && P.typeDND == Int32(TW_XWT_DND.rawValue))
        #expect(P.typeDock == Int32(TW_XWT_DOCK.rawValue) && P.typeDesktop == Int32(TW_XWT_DESKTOP.rawValue))
    }

    @Test func theAppIdIsTheWMClassWithoutControlCharactersAndNotTooLong() {
        #expect(XWindowPolicy.appID(class: "XTerm", instance: "xterm") == "XTerm")
        #expect(XWindowPolicy.appID(class: nil, instance: "xterm") == "xterm")
        #expect(XWindowPolicy.appID(class: "", instance: "xterm") == "xterm")
        #expect(XWindowPolicy.appID(class: nil, instance: nil) == nil)
        #expect(XWindowPolicy.appID(class: "", instance: "") == nil)
        #expect(XWindowPolicy.appID(class: "A\u{1B}[31mB\u{7F}\n", instance: nil) == "A[31mB")
        #expect(XWindowPolicy.appID(class: "\u{1}\u{2}", instance: "ok") == "ok")
        let long = XWindowPolicy.appID(class: String(repeating: "é", count: 300), instance: nil)
        #expect(long.map { $0.utf8.count <= 255 } == true)
        #expect(long.map { $0.unicodeScalars.allSatisfy { $0 == "é" } } == true)
    }

    // MARK: whom Force Quit may kill

    @Test func forceQuitNeverNamesXwaylandTheWindowServerOrInit() {
        #expect(XWindowPolicy.killable(claimed: 4242, own: 100, xwayland: 200) == 4242)
        #expect(XWindowPolicy.killable(claimed: 100, own: 100, xwayland: 200) == nil)
        #expect(XWindowPolicy.killable(claimed: 200, own: 100, xwayland: 200) == nil)
        #expect(XWindowPolicy.killable(claimed: 1, own: 100, xwayland: 200) == nil)
        #expect(XWindowPolicy.killable(claimed: 0, own: 100, xwayland: 200) == nil)
        #expect(XWindowPolicy.killable(claimed: -1, own: 100, xwayland: 200) == nil)
        // Xwayland not running yet (0): a claim of 0 is still nobody.
        #expect(XWindowPolicy.killable(claimed: 0, own: 100, xwayland: 0) == nil)
    }

    // MARK: configure requests

    @Test func aManagedWindowKeepsItsPlaceAndAnUnmanagedOneGetsWhatItAsked() {
        let cur = (x: Int32(20), y: Int32(30), width: Int32(200), height: Int32(100))
        let ask = (x: Int32(500), y: Int32(600), width: Int32(300), height: Int32(0))
        // Everything asked: a managed window's place is still the WindowServer's, and no size is zero.
        let m = XWindowPolicy.grant(mask: 15, requested: ask, current: cur, managed: true)
        #expect(m.x == 20 && m.y == 30 && m.width == 300 && m.height == 1)
        let u = XWindowPolicy.grant(mask: 15, requested: ask, current: cur, managed: false)
        #expect(u.x == 500 && u.y == 600 && u.width == 300 && u.height == 1)
        // Only what was asked changes.
        let w = XWindowPolicy.grant(mask: 4, requested: ask, current: cur, managed: false)
        #expect(w.x == 20 && w.y == 30 && w.width == 300 && w.height == 100)
        let none = XWindowPolicy.grant(mask: 0, requested: ask, current: cur, managed: false)
        #expect(none == cur)
    }

    // MARK: the server

    private func make(xwayland: Bool, file: String? = nil) throws -> (Server, String) {
        let dir = "\(scratchBase)/xw-\(getpid())-\(xwayland ? 1 : 0)"
        mkdir(dir, 0o700)
        let s = try Server(.headless(sizes: [.init(1024, 768)], refreshMilliHz: 1_000_000), socket: dir + "/w",
                           xwayland: xwayland, xwaylandDisplayFile: file)
        return (s, dir)
    }

    private func clean(_ s: Server, _ dir: String) {
        s.shutdown()
        unlink(dir + "/w"); unlink(dir + "/w.lock"); unlink(dir + "/x")
        rmdir(dir)
    }

    @Test func offByDefaultThereIsNoXServerAndNoDisplay() throws {
        let (s, dir) = try make(xwayland: false, file: nil)
        defer { clean(s, dir) }
        s.frame()
        #expect(!s.compositor.xwaylandWanted)
        #expect(s.compositor.xwaylandServer == nil)
        #expect(s.compositor.xwaylandDisplayName == nil)
        #expect(s.compositor.xwaylandPID == 0)
        #expect(s.compositor.overrides.isEmpty)
    }

    @Test func askedForItMakesTheDisplayAtOnceAndStartsNoProcess() throws {
        guard tw_xwayland_available(), tw_xwayland_executable_found() else { return }
        let dir0 = "\(scratchBase)/xwf-\(getpid())"
        mkdir(dir0, 0o700)
        let file = dir0 + "/x"
        defer { unlink(file); rmdir(dir0) }
        let (s, dir) = try make(xwayland: true, file: file)
        defer { clean(s, dir) }
        s.frame()
        let name = try #require(s.compositor.xwaylandDisplayName)
        #expect(name.hasPrefix(":") && Int(name.dropFirst()) != nil)
        // Lazy: the X server runs when an X client comes, not before.
        #expect(s.compositor.xwaylandPID == 0)
        let written = try String(contentsOfFile: file, encoding: .utf8)
        #expect(written == name + "\n")
        s.shutdown()
        // It ends with the server: the name is no longer handed out, the file goes.
        #expect(s.compositor.xwaylandDisplayName == nil)
        #expect(access(file, F_OK) != 0)
    }
}
}
