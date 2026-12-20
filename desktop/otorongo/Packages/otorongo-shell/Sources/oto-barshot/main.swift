// SPDX-License-Identifier: BSD-2-Clause
//
// oto-barshot: the menu bar as SystemUIServer draws it, with the menus of a
// 10.2 reference screenshot, written as a PNG for otorongo-refcheck (PHASE4
// S2.9). A development tool, not part of the product.
//
//   oto-barshot empty OUT.png    the Finder's bar, the volume and the clock
//   oto-barshot full OUT.png     Address Book's bar, its application menu
//                                open with Preferences… under the pointer
//   oto-barshot system OUT.png   the system menu open over `empty`'s bar (no
//                                reference: REFERENCE-SCREENS §5)
//   oto-barshot about OUT.png    About This Computer, its window alone
//                                (compare by eye with `aboutgui`)
//
// The picture is the display's top left, 1024 wide, over white.

import Foundation
@_spi(Otorongo) import AppKit
@_spi(Otorongo) import CoreGraphics
@_spi(Otorongo) import OtoIPC
@_spi(Otorongo) import OtoPlatform
import MenuBarCore
import MenuExtras
import WaylandClient

/// An application that describes itself at once.
@MainActor
final class Fixed: MenuCalls {
    let model: MenuBarModel
    init(_ model: MenuBarModel) { self.model = model }
    func subscribe(_ address: String, ready: @escaping @MainActor () -> Void,
                   changed: @escaping @MainActor () -> Void) -> AnyObject {
        ready()
        return NSObject()
    }
    func describe(_ address: String,
                  reply: @escaping @MainActor (Result<(model: MenuBarModel, enablement: [String: Enablement]),
                                                      MenuWireError>) -> Void) -> AnyObject {
        reply(.success((model, [:])))
        return NSObject()
    }
    func validate(_ address: String,
                  reply: @escaping @MainActor (Result<(enablement: [String: Enablement],
                                                       states: [String: Command.State]),
                                                      MenuWireError>) -> Void) -> AnyObject { NSObject() }
    func activate(_ address: String, verb: String,
                  reply: @escaping @MainActor (Result<CommandResult, MenuWireError>) -> Void) -> AnyObject { NSObject() }
}

struct Level: VolumeFeed {
    func volume() -> Int? { 100 }
    func setVolume(_ volume: Int) {}
}

func command(_ title: String, key: KeyEquivalent? = nil) -> OtoIPC.MenuItem {
    .command(Command(title, title, key: key, summary: title))
}

/// A menu with one row, so that its title can open.
func stub(_ title: String) -> Menu { Menu(title, [command(title)]) }

/// About This Computer's window, with fixed figures.
@MainActor func shootAbout(_ out: String) -> Int32 {
    let target = MoreInfoTarget {}
    let panel = AboutPanel.make(ComputerInfo(system: "FreeBSD 15.2", memoryMB: 32768, processor: "12 x Cortex-A720"),
                                moreInfo: target)
    panel.orderFront(nil)
    panel.display()
    guard let backend = panel._backend as? OffscreenWindowBackend, let image = backend.image,
          let png = image.pngData(), FileManager.default.createFile(atPath: out, contents: png) else { return 1 }
    withExtendedLifetime(target) {}
    return 0
}

@MainActor func shoot(_ scene: String, _ out: String) -> Int32 {
    let app = NSApplication.shared
    app._backend = OffscreenBackendProvider()
    if scene == "about" { return shootAbout(out) }
    let window = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 1024, height: MenuBarMetrics.height),
                          styleMask: [], backing: .buffered, defer: false)
    let name: String, menus: [Menu]
    switch scene {
    case "empty", "system":
        name = "Finder"
        menus = [stub("Finder")] + ["File", "Edit", "View", "Go", "Window", "Help"].map(stub)
    case "full":
        name = "Address Book"
        let services = Menu("Services", [command("None")])
        let application = Menu(name, [
            command("About Address Book"), command("Preferences\u{2026}"), .separator, .submenu(services), .separator,
            command("Hide Address Book", key: .cmd("h")), command("Hide Others"), command("Show All"), .separator,
            command("Quit Address Book", key: .cmd("q")),
        ])
        menus = [application] + ["File", "Edit", "View", "Card", "Window"].map(stub)
    default:
        return 2
    }
    let extras = ExtraHost()
    let bar = MenuBar(window: window, calls: Fixed(MenuBarModel(appName: name, menus: menus)), extras: extras)
    let view = MenuBarView(bar: bar, frame: NSRect(x: 0, y: 0, width: 1024, height: MenuBarMetrics.height))
    window.contentView = view
    bar.onChange = { view.needsDisplay = true }
    window.orderFront(nil)
    bar.follow(ShellFocus(app: 1, appID: name, menuAddress: "menus.shot.1"))

    // The extras, over the sockets a helper would use: the clock at the
    // reference's time (Wednesday 4:10 PM), and the volume.
    var held: [Int32] = []
    var clock = ClockExtra(now: { 0 })
    var shown = clock.item()
    shown.title = ClockExtra.title(weekday: 3, hour: 16, minute: 10)
    var volume = VolumeExtra(feed: Level())
    for item in [volume.item(), shown] {
        guard let pair = try? IPC.socketPair(), let message = try? MenuExtraWire.item(item) else { return 1 }
        extras.adopt(pair.1)
        held.append(pair.0)
        guard (try? IPC.send(message, on: pair.0)) != nil else { return 1 }
    }
    let end = Date().addingTimeInterval(1)
    while extras.extras.count < 2, Date() < end {
        _ = RunLoop.current.run(mode: .default, before: Date().addingTimeInterval(0.005))
    }
    guard extras.extras.count == 2 else { return 1 }

    var menu: OffscreenMenuSurface?
    var openTitle = 1
    if scene != "empty" {
        if scene == "system" { openTitle = 0 }
        let title = bar.items[openTitle].frame
        bar.tracker.pointerDown(at: NSPoint(x: title.midX, y: title.midY))
        menu = OffscreenMenuSurface.opened.last
        // Preferences…, or the system menu's first row.
        menu?.tracker.pointerMoved(x: 40, y: scene == "full" ? 4 + 19 + 9 : 4 + 9)
    }
    window.display()
    guard let backend = window._backend as? OffscreenWindowBackend, let barImage = backend.image,
          let canvas = unsafe CGContext(data: nil, width: 1024, height: 400, bitsPerComponent: 8, bytesPerRow: 0,
                                 space: CGColorSpace(name: CGColorSpace.sRGB)!,
                                 bitmapInfo: CGImageAlphaInfo.premultipliedFirst.rawValue
                                     | CGBitmapInfo.byteOrder32Little.rawValue) else { return 1 }
    canvas.setFillColor(CGColor(gray: 1, alpha: 1))
    canvas.fill(CGRect(x: 0, y: 0, width: 1024, height: 400))
    canvas.draw(barImage, in: CGRect(x: 0, y: 400 - 22, width: 1024, height: 22))
    if let menu, let image = menu.image {
        let x = bar.items[openTitle].frame.minX
        canvas.draw(image, in: CGRect(x: x, y: 400 - 22 - menu.size.height, width: menu.size.width,
                                      height: menu.size.height))
        print("menu \(Int(x)),22 \(Int(menu.size.width))x\(Int(menu.size.height))")
    }
    for item in bar.items { print("item \(Int(item.frame.minX))..\(Int(item.frame.maxX)) \(item.text)") }
    guard let png = canvas.makeImage()?.pngData(), FileManager.default.createFile(atPath: out, contents: png) else {
        return 1
    }
    for fd in held { close(fd) }
    return 0
}

let arguments = CommandLine.arguments
guard arguments.count == 3 else {
    print("usage: oto-barshot empty|full|system|about OUT.png")
    exit(2)
}
exit(MainActor.assumeIsolated { shoot(arguments[1], arguments[2]) })
