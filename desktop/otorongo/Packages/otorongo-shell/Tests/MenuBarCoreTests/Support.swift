// SPDX-License-Identifier: BSD-2-Clause

import Testing
import Foundation
@_spi(Otorongo) import AppKit
@_spi(Otorongo) import OtoIPC
@testable import MenuBarCore

/// A bar window drawn offscreen.
@MainActor
func barWindow() -> NSWindow {
    let app = NSApplication.shared
    for w in app.windows { w.close() }
    app._backend = OffscreenBackendProvider()
    let w = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 600, height: 22), styleMask: [],
                     backing: .buffered, defer: false)
    w.orderFront(nil)
    return w
}

/// Press the key `code` as the open menu hears it.
@MainActor
func press(_ code: Int, in w: NSWindow) {
    let chars = String(Character(UnicodeScalar(code)!))
    NSApp.sendEvent(NSEvent.keyEvent(with: .keyDown, location: .zero, modifierFlags: [], timestamp: 0,
                                     windowNumber: w.windowNumber, context: nil, characters: chars,
                                     charactersIgnoringModifiers: chars, isARepeat: false, keyCode: 0)!)
}

/// Turn the run loop until `done()`, at most `seconds`.
@MainActor
@discardableResult
func spin(_ seconds: Double = 0.5, serving: () -> Void = {}, until done: () -> Bool) -> Bool {
    let end = Date().addingTimeInterval(seconds)
    while !done() {
        guard Date() < end else { return false }
        serving()
        _ = RunLoop.current.run(mode: .default, before: Date().addingTimeInterval(0.002))
    }
    return true
}

/// "File": New (⌘N), a separator, Recent ▸ (Notes), then whatever else.
func fileMenu(new: String = "New", state: Command.State = .off, extra: [OtoIPC.MenuItem] = []) -> Menu {
    Menu("File", [
        .command(Command("new:", new, key: .cmd("n"), summary: new, state: state)),
        .separator,
        .submenu(Menu("Recent", [.command(Command("open:", "Notes", summary: "Notes"))])),
    ] + extra)
}

func model(_ menus: [Menu]) -> MenuBarModel { MenuBarModel(appName: "Writer", menus: menus) }

let appMenu = Menu("Writer", [.command(Command("terminate:", "Quit Writer", key: .cmd("q"), summary: "Quit"))])

/// An application the test answers for.
@MainActor
final class FakeCalls: MenuCalls {
    private(set) var asked: [String] = []
    private var ready: [() -> Void] = []
    var changed: (() -> Void)?
    private var describes: [(Result<(model: MenuBarModel, enablement: [String: Enablement]), MenuWireError>) -> Void] = []
    private var validates: [(Result<(enablement: [String: Enablement], states: [String: Command.State]),
                                    MenuWireError>) -> Void] = []

    func subscribe(_ address: String, ready: @escaping @MainActor () -> Void,
                   changed: @escaping @MainActor () -> Void) -> AnyObject {
        asked.append("subscribe \(address)")
        self.ready.append(ready)
        self.changed = changed
        return NSObject()
    }

    func describe(_ address: String,
                  reply: @escaping @MainActor (Result<(model: MenuBarModel, enablement: [String: Enablement]),
                                                      MenuWireError>) -> Void) -> AnyObject {
        asked.append("describe \(address)")
        describes.append(reply)
        return NSObject()
    }

    func validate(_ address: String,
                  reply: @escaping @MainActor (Result<(enablement: [String: Enablement],
                                                       states: [String: Command.State]),
                                                      MenuWireError>) -> Void) -> AnyObject {
        asked.append("validate \(address)")
        validates.append(reply)
        return NSObject()
    }

    func activate(_ address: String, verb: String,
                  reply: @escaping @MainActor (Result<CommandResult, MenuWireError>) -> Void) -> AnyObject {
        asked.append("activate \(address) \(verb)")
        return NSObject()
    }

    func subscribed() { ready.removeFirst()() }

    func describe(_ menus: [Menu], _ enablement: [String: Enablement] = [:]) {
        describes.removeFirst()(.success((model(menus), enablement)))
    }

    func failDescribe() { describes.removeFirst()(.failure(.service("no"))) }

    func validate(_ enablement: [String: Enablement], _ states: [String: Command.State] = [:], at i: Int = 0) {
        validates.remove(at: i)(.success((enablement, states)))
    }

    var describesWaiting: Int { describes.count }
}

/// Everything here shares `NSApp` and the one menu that may be open.
@Suite(.serialized) enum Bar {}
