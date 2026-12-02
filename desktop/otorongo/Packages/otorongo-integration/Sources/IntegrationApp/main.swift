// SPDX-License-Identifier: BSD-2-Clause
//
// The app the integration tests run under a headless WindowServer. It shows
// one titled window and reports on standard output, one line each:
//   frame <w> <h>     the window's frame size, once a frame of it is shown
//   key <chars>       a keyDown that reached the content view
//   menu at <x> <y>   a menu opened ("m" typed), its popup at (x, y) in the
//                     window's top-left coordinates
//   chose <title>     the menu's item chosen ("dismissed" if none)
//   popup menu at <x> <y>   the first menu opened, reported once (meant
//                     for the pop-up button's), in top-left coordinates
//   popup <title>     the pop-up button's item chosen
//   resized <w> <h>   the window was resized
//   closed            the window closed
//   heard <object> <n>   (OTO_IT_NOTES=1) the distributed notification
//                     "org.otorongo.it.ping", with its userInfo's n
// With OTO_IT_PING=<text> it posts that notification, <text> its object.
// With OTO_IT_DRAG, a box 10…60 across and up in the content that drags the
// text OTO_IT_DRAG_TEXT, and a box 150…250 across and 10…60 up that takes
// text ("refuse": it answers no operation; "fill": the whole content takes
// it, and nothing is dragged from this app):
//   drop <text> own|foreign   what was dropped, and whose
//   drag ended <operation>    the source's end, the operation's raw value
// With OTO_IT_DRAG_FILES=1 the box drags two files' URLs and lets another
// application do anything with them, and a "fill" box takes files, saying
//   files <path> <path>…      what was dropped
// With OTO_IT_DRAG=late the first drag is begun as the button comes up, too
// late for the system to carry it.
//   moved                     the first `mouseMoved`, which no button held
// With OTO_IT_WORKSPACE=<bundle> it watches NSWorkspace once it has a frame,
// opens that application, opens it again once it is listed, then quits it:
//   ws running <name>…        what ran at first, the one in front marked *
//   ws opened <identifier> <pid>   what `openApplication` gave
//   ws <what> <identifier or name> <pid>   each notification: launch,
//                     activate, deactivate, terminate
//   ws ended <isTerminated> <count>   after the termination, and how many run
// With OTO_IT_WORKSPACE_FILES=<file>:<file> the first opening hands over the
// first file (the application is started with it) and the second the other
// (it is running by then). An application started with OTO_IT_OPENLOG=<path>
// appends what its delegate is asked to open there, a line to each request:
//   open <path> <path>…
// and exits when the window closes. With OTO_IT_ASYNC=1 it runs AppKit from
// an async main, after `dispatchMain()`, where the main actor's loop is not
// the main queue's.

import Foundation
@_spi(Otorongo) import AppKit
@_spi(Otorongo) import WaylandClient

@MainActor func report(_ line: String) {
    FileHandle.standardOutput.write(Data((line + "\n").utf8))
}

@Responder
final class DragBox: NSView, NSDraggingSource {
    var text = "text"
    private var dragging = false
    var files = false
    /// Begin the first drag at the release.
    var late = false
    override func mouseUp(with event: NSEvent) {
        if late {
            late = false
            begin(event)
        }
    }
    override func acceptsFirstMouse(for event: NSEvent?) -> Bool { true }
    override func draw(_ dirtyRect: NSRect) {
        NSColor(calibratedWhite: 0.3, alpha: 1).setFill()
        bounds.fill()
    }
    override func mouseDown(with event: NSEvent) { dragging = false }
    override func mouseDragged(with event: NSEvent) {
        guard !dragging, !late else { return }
        dragging = true
        begin(event)
    }
    private func begin(_ event: NSEvent) {
        let item = NSDraggingItem(pasteboardWriter: text as NSString)
        let picture = NSImage(size: bounds.size)
        picture.lockFocus()
        NSColor(calibratedWhite: 0.5, alpha: 1).setFill()
        NSRect(origin: .zero, size: bounds.size).fill()
        picture.unlockFocus()
        item.setDraggingFrame(bounds, contents: picture)
        let urls = ["/tmp/one", "/tmp/two words"].map { NSDraggingItem(pasteboardWriter: URL(fileURLWithPath: $0) as NSURL) }
        beginDraggingSession(with: files ? urls : [item], event: event, source: self)
    }
    func draggingSession(_ session: NSDraggingSession,
                         sourceOperationMaskFor context: NSDraggingContext) -> NSDragOperation {
        files ? .every : .copy
    }
    func draggingSession(_ session: NSDraggingSession, endedAt screenPoint: NSPoint, operation: NSDragOperation) {
        report("drag ended \(operation.rawValue)")
    }
}

@Responder
final class DropBox: NSView {
    var refuses = false
    override func draw(_ dirtyRect: NSRect) {
        NSColor(calibratedWhite: 0.8, alpha: 1).setFill()
        bounds.fill()
    }
    override func draggingEntered(_ sender: any NSDraggingInfo) -> NSDragOperation { refuses ? [] : .copy }
    override func performDragOperation(_ sender: any NSDraggingInfo) -> Bool {
        if sender.draggingPasteboard.availableType(from: [.fileURL]) != nil {
            let urls = sender.draggingPasteboard.readObjects(forClasses: [NSURL.self], options: nil) as? [URL]
            report("files " + (urls ?? []).map(\.path).joined(separator: "|"))
            return true
        }
        report("drop \(sender.draggingPasteboard.string(forType: .string) ?? "?") "
               + (sender.draggingSource == nil ? "foreign" : "own"))
        return true
    }
}

@MainActor func addDragBoxes(to view: NSView) {
    let environment = ProcessInfo.processInfo.environment
    guard let mode = environment["OTO_IT_DRAG"] else { return }
    view.window?.acceptsMouseMovedEvents = true
    let drop = DropBox(frame: mode == "fill" ? view.bounds : NSRect(x: 150, y: 10, width: 100, height: 50))
    drop.refuses = mode == "refuse"
    drop.registerForDraggedTypes([.string, .fileURL])
    view.addSubview(drop)
    guard mode != "fill" else { return }
    let box = DragBox(frame: NSRect(x: 10, y: 10, width: 50, height: 50))
    box.text = environment["OTO_IT_DRAG_TEXT"] ?? "dragged"
    box.files = environment["OTO_IT_DRAG_FILES"] == "1"
    box.late = mode == "late"
    view.addSubview(box)
}

/// Takes the keyboard and reports keys; "m" opens a menu.
@Responder
final class KeyView: NSView {
    override var acceptsFirstResponder: Bool { true }
    private var toldOfMoving = false
    override func mouseMoved(with event: NSEvent) {
        if !toldOfMoving { report("moved") }
        toldOfMoving = true
    }
    override func keyDown(with event: NSEvent) {
        let chars = event.characters ?? ""
        report("key \(chars)")
        if chars == "m" { openMenu() }
    }
    override func draw(_ dirtyRect: NSRect) {
        guard let c = NSGraphicsContext.current?.cgContext else { return }
        c.setFillColor(CGColor(red: 1, green: 1, blue: 1, alpha: 1))
        c.fill(bounds)
    }

    func openMenu() {
        guard let w = window else { return }
        let menu = NSMenu(title: "Test")
        for t in ["Alpha", "Beta", "Gamma"] {
            let item = NSMenuItem(title: t, action: Selector("chooseItem:"), keyEquivalent: "")
            item.target = NSApp.delegate as AnyObject?
            menu.addItem(item)
        }
        let tracker = MenuTracking.begin(menu, in: w, anchor: NSRect(x: 20, y: 100, width: 100, height: 20),
                                         checked: nil) { item in
            report("chose \(item?.title ?? "dismissed")")
        }
        guard tracker != nil, let s = (NSApp._backend as? WaylandBackendProvider)?.lastMenu else {
            report("menu failed"); return
        }
        let t = Timer(fire: Date().addingTimeInterval(0.005), interval: 0.005, repeats: true) { t in
            nonisolated(unsafe) let timer = t
            MainActor.assumeIsolated {
                guard let p = s.popup?.placement else { return }
                unsafe timer.invalidate()
                report("menu at \(p.x) \(p.y)")
            }
        }
        RunLoop.current.add(t, forMode: .common)
    }
}

@Responder
final class Controller: NSObject, NSApplicationDelegate, NSWindowDelegate {
    var window: NSWindow!

    /// What the delegate is asked to open goes to `OTO_IT_OPENLOG`.
    func application(_ sender: NSApplication, openFiles filenames: [String]) {
        guard let path = ProcessInfo.processInfo.environment["OTO_IT_OPENLOG"] else { return }
        let line = Data(("open " + filenames.joined(separator: " ") + "\n").utf8)
        if let log = FileHandle(forWritingAtPath: path) {
            _ = try? log.seekToEnd()
            try? log.write(contentsOf: line)
            try? log.close()
        } else {
            _ = FileManager.default.createFile(atPath: path, contents: line)
        }
        sender.reply(toOpenOrPrint: .success)
    }

    func applicationDidFinishLaunching(_ notification: Notification) {
        window = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 300, height: 200),
                          styleMask: [.titled, .closable, .miniaturizable, .resizable],
                          backing: .buffered, defer: false)
        distributedNotifications()
        window.title = "Integration"
        window.delegate = self
        let view = KeyView(frame: NSRect(x: 0, y: 0, width: 300, height: 200))
        window.contentView = view
        // A pop-up button at the top right: 160…280 across, 27…50 down from
        // the content's top-left.
        let popUp = NSPopUpButton(frame: NSRect(x: 160, y: 150, width: 120, height: 23), pullsDown: false)
        popUp.addItems(withTitles: ["Dollars", "Euros", "Yen"])
        popUp.target = self
        popUp.action = Selector("popUpChose:")
        view.addSubview(popUp)
        self.popUp = popUp
        addDragBoxes(to: view)
        watchPopUpMenu()
        window.makeKeyAndOrderFront(nil)
        _ = window.makeFirstResponder(view)
        watchForFirstFrame()
    }

    private static let ping = Notification.Name("org.otorongo.it.ping")

    func distributedNotifications() {
        let environment = ProcessInfo.processInfo.environment
        let center = DistributedNotificationCenter.default()
        if environment["OTO_IT_NOTES"] == "1" {
            center.addObserver(self, selector: Selector("pinged:"), name: Self.ping, object: nil)
        }
        if let text = environment["OTO_IT_PING"] {
            center.post(name: Self.ping, object: text, userInfo: ["n": 7])
        }
    }

    @IBAction func pinged(_ notification: Notification) {
        report("heard \(notification.object as? String ?? "?") \(notification.userInfo?["n"] as? Int ?? 0)")
    }

    /// The menu items' action: the item is chosen (reported by the menu's
    /// completion).
    @IBAction func chooseItem(_ sender: Any?) {}

    var popUp: NSPopUpButton?
    private var workspace: WorkspaceReporter?

    /// The pop-up button's action: report what it now shows.
    @IBAction func popUpChose(_ sender: Any?) {
        report("popup \((sender as? NSPopUpButton)?.titleOfSelectedItem ?? "?")")
    }

    /// Report where the pop-up button's menu opened, once it has.
    func watchPopUpMenu() {
        let t = Timer(fire: Date().addingTimeInterval(0.005), interval: 0.005, repeats: true) { t in
            nonisolated(unsafe) let timer = t
            MainActor.assumeIsolated {
                guard let s = (NSApp._backend as? WaylandBackendProvider)?.lastMenu,
                      let p = s.popup?.placement else { return }
                unsafe timer.invalidate()
                report("popup menu at \(p.x) \(p.y)")
            }
        }
        RunLoop.current.add(t, forMode: .common)
    }

    /// Report the frame once the compositor has shown a frame of it.
    func watchForFirstFrame() {
        let t = Timer(fire: Date().addingTimeInterval(0.005), interval: 0.005, repeats: true) { [weak self] t in
            nonisolated(unsafe) let timer = t
            MainActor.assumeIsolated {
                guard let self, let w = self.window,
                      let b = w._backend as? WaylandWindowBackend, let s = b.surface, s.frameCount > 0 else { return }
                unsafe timer.invalidate()
                report("frame \(Int(w.frame.width)) \(Int(w.frame.height))")
                if let bundle = ProcessInfo.processInfo.environment["OTO_IT_WORKSPACE"] {
                    self.workspace = WorkspaceReporter(bundle: bundle)
                }
            }
        }
        RunLoop.current.add(t, forMode: .common)
    }

    func windowDidResize(_ notification: Notification) {
        guard let w = window else { return }
        report("resized \(Int(w.frame.width)) \(Int(w.frame.height))")
    }

    func windowDidMiniaturize(_ notification: Notification) {
        report("miniaturized")
    }

    func windowWillClose(_ notification: Notification) {
        report("closed")
        exit(0)
    }
}

/// A strip across the top of the screen, as the menu bar is: a press opens a
/// menu below it. With OTO_IT_LAYER=1, on the shell's connection.
///   layer <w> <h>     the strip's size, once a frame of it is shown
///   menu at <x> <y>, chose <title>   as above
///   strip dragged <x>, strip up <x>   the strip's own drag and release
///   walked to <x>     with a menu open, the pointer reached a second title
///                     (x ≥ 200): its menu replaces the first, with no press
@Responder
final class StripView: NSView {
    /// The strip's window can't be key, so every press is a first one.
    override func acceptsFirstMouse(for event: NSEvent?) -> Bool { true }
    override var acceptsFirstResponder: Bool { true }

    override func draw(_ dirtyRect: NSRect) {
        guard let c = NSGraphicsContext.current?.cgContext else { return }
        c.setFillColor(CGColor(red: 0, green: 1, blue: 0, alpha: 1))
        c.fill(bounds)
    }

    /// The right half of the strip opens nothing.
    override func mouseDown(with event: NSEvent) {
        if event.locationInWindow.x < 500 { openMenu(at: 40, titles: ["Alpha", "Beta", "Gamma"]) }
    }

    override func mouseDragged(with event: NSEvent) {
        report("strip dragged \(Int(event.locationInWindow.x))")
        pointer(event)
    }

    override func mouseUp(with event: NSEvent) { report("strip up \(Int(event.locationInWindow.x))") }

    private var walked = false
    private func pointer(_ event: NSEvent) {
        guard !walked, MenuTracking.current != nil, event.locationInWindow.x >= 200 else { return }
        walked = true
        report("walked to \(Int(event.locationInWindow.x))")
        openMenu(at: 200, titles: ["Delta", "Epsilon"])
    }
    override func mouseMoved(with event: NSEvent) { pointer(event) }

    private func openMenu(at x: CGFloat, titles: [String]) {
        guard let w = window else { return }
        let menu = NSMenu(title: "Strip")
        menu.autoenablesItems = false
        for t in titles { menu.addItem(NSMenuItem(title: t, action: nil, keyEquivalent: "")) }
        let tracker = MenuTracking.begin(menu, in: w, anchor: NSRect(x: x, y: 0, width: 60, height: bounds.height),
                                         checked: nil) { item in
            report("chose \(item?.title ?? "dismissed")")
        }
        guard tracker != nil, let s = (NSApp._backend as? WaylandBackendProvider)?.lastMenu else {
            report("menu failed"); return
        }
        reportPlacement(of: s)
    }
}

@MainActor func reportPlacement(of s: WaylandMenuSurface) {
    let t = Timer(fire: Date().addingTimeInterval(0.005), interval: 0.005, repeats: true) { t in
        nonisolated(unsafe) let timer = t
        MainActor.assumeIsolated {
            guard let p = s.popup?.placement else { return }
            unsafe timer.invalidate()
            report("menu at \(p.x) \(p.y)")
        }
    }
    RunLoop.current.add(t, forMode: .common)
}

@MainActor final class StripController: NSObject, NSApplicationDelegate {
    var window: NSWindow!

    func applicationDidFinishLaunching(_ notification: Notification) {
        window = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 100, height: 22), styleMask: [],
                          backing: .buffered, defer: false)
        window._layerPlacement = LayerPlacement(level: .top, edges: [.top, .left, .right], exclusiveZone: 22,
                                                keyboard: .never, name: "menubar")
        let strip = StripView(frame: NSRect(x: 0, y: 0, width: 100, height: 22))
        strip.autoresizingMask = [.width, .height]
        window.contentView = strip
        window.acceptsMouseMovedEvents = true
        _ = window.makeFirstResponder(strip)
        window.orderFront(nil)
        let t = Timer(fire: Date().addingTimeInterval(0.005), interval: 0.005, repeats: true) { [weak self] t in
            nonisolated(unsafe) let timer = t
            MainActor.assumeIsolated {
                guard let w = self?.window, let l = (w._backend as? WaylandWindowBackend)?.layer,
                      l.frameCount > 0, w.frame.width > 100 else { return }
                unsafe timer.invalidate()
                report("layer \(Int(w.frame.width)) \(Int(w.frame.height))")
            }
        }
        RunLoop.current.add(t, forMode: .common)
    }
}

/// What `OTO_IT_WORKSPACE` does (see the header).
@MainActor
final class WorkspaceReporter {
    private let bundle: URL
    private var other: NSRunningApplication?
    private var reopened = false
    private var tokens: [any NSObjectProtocol] = []

    init(bundle: String) {
        self.bundle = URL(fileURLWithPath: bundle)
        let workspace = unsafe NSWorkspace.shared
        for (name, word) in [(NSWorkspace.didLaunchApplicationNotification, "launch"),
                             (NSWorkspace.didActivateApplicationNotification, "activate"),
                             (NSWorkspace.didDeactivateApplicationNotification, "deactivate"),
                             (NSWorkspace.didTerminateApplicationNotification, "terminate")] {
            tokens.append(workspace.notificationCenter.addObserver(forName: name, object: nil, queue: nil) {
                [weak self] note in
                let application = note.userInfo?[NSWorkspace.applicationUserInfoKey] as? NSRunningApplication
                MainActor.assumeIsolated {
                    guard let application else { return }
                    self?.heard(word, application)
                }
            })
        }
        report("ws running " + workspace.runningApplications.map {
            ($0.localizedName ?? "?") + ($0.isActive ? "*" : "")
        }.joined(separator: " "))
        open()
    }

    /// The files of the first and of the second opening, if asked for.
    private let files = ProcessInfo.processInfo.environment["OTO_IT_WORKSPACE_FILES"]
        .map { $0.split(separator: ":").map { URL(fileURLWithPath: String($0)) } } ?? []
    private var openings = 0

    private func open() {
        let handler: @Sendable (NSRunningApplication?, (any Error)?) -> Void = { application, error in
            // On a thread of its own: back to the application's.
            RunLoop.main.add(Timer(timeInterval: 0, repeats: false) { _ in
                MainActor.assumeIsolated { [weak self] in self?.opened(application, error) }
            }, forMode: .common)
        }
        openings += 1
        if openings <= files.count {
            unsafe NSWorkspace.shared.open([files[openings - 1]], withApplicationAt: bundle,
                                    configuration: NSWorkspace.OpenConfiguration(), completionHandler: handler)
        } else {
            unsafe NSWorkspace.shared.openApplication(at: bundle, configuration: NSWorkspace.OpenConfiguration(),
                                               completionHandler: handler)
        }
    }

    private func opened(_ application: NSRunningApplication?, _ error: (any Error)?) {
        guard let application else { return report("ws failed \(error?.localizedDescription ?? "?")") }
        report("ws opened \(application.bundleIdentifier ?? "?") \(application.processIdentifier)")
        if other != nil {
            _ = other?.terminate()
        } else {
            other = application
        }
    }

    private func heard(_ word: String, _ application: NSRunningApplication) {
        report("ws \(word) \(application.bundleIdentifier ?? application.localizedName ?? "?") "
               + "\(application.processIdentifier)")
        // Once it is the one in front, it has launched: open it again.
        if word == "activate", application == other, !reopened {
            reopened = true
            open()
        }
        if word == "terminate" {
            report(unsafe "ws ended \(application.isTerminated) \(NSWorkspace.shared.runningApplications.count)")
        }
    }
}

@MainActor func start() {
    if ProcessInfo.processInfo.environment["OTO_IT_LAYER"] == "1" {
        let strip = StripController()
        NSApplication.shared.delegate = strip
        withExtendedLifetime(strip) { NSApplication.shared.run() }
        return
    }
    let controller = Controller()
    NSApplication.shared.delegate = controller
    withExtendedLifetime(controller) { NSApplication.shared.run() }
}

if ProcessInfo.processInfo.environment["OTO_IT_ASYNC"] == "1" {
    Task { @MainActor in start() }
    dispatchMain()
} else {
    MainActor.assumeIsolated { start() }
}
