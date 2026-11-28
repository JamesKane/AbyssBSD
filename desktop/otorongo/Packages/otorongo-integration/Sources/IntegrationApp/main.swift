// SPDX-License-Identifier: BSD-2-Clause
//
// The app the integration tests run under a headless WindowServer. It shows
// one titled window and reports on standard output, one line each:
//   frame <w> <h>     the window's frame size, once a frame of it is shown
//   key <chars>       a keyDown that reached the content view
//   resized <w> <h>   the window was resized
//   closed            the window closed
// and exits when the window closes.

import Foundation
@_spi(Otorongo) import AppKit
import WaylandClient

@MainActor func report(_ line: String) {
    FileHandle.standardOutput.write(Data((line + "\n").utf8))
}

/// Takes the keyboard and reports keys.
@Responder
final class KeyView: NSView {
    override var acceptsFirstResponder: Bool { true }
    override func keyDown(with event: NSEvent) {
        report("key \(event.characters ?? "")")
    }
    override func draw(_ dirtyRect: NSRect) {
        guard let c = NSGraphicsContext.current?.cgContext else { return }
        c.setFillColor(CGColor(red: 1, green: 1, blue: 1, alpha: 1))
        c.fill(bounds)
    }
}

@Responder
final class Controller: NSObject, NSApplicationDelegate, NSWindowDelegate {
    var window: NSWindow!

    func applicationDidFinishLaunching(_ notification: Notification) {
        window = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 300, height: 200),
                          styleMask: [.titled, .closable, .miniaturizable, .resizable],
                          backing: .buffered, defer: false)
        window.title = "Integration"
        window.delegate = self
        let view = KeyView(frame: NSRect(x: 0, y: 0, width: 300, height: 200))
        window.contentView = view
        window.makeKeyAndOrderFront(nil)
        _ = window.makeFirstResponder(view)
        watchForFirstFrame()
    }

    /// Report the frame once the compositor has shown a frame of it.
    func watchForFirstFrame() {
        let t = Timer(fire: Date().addingTimeInterval(0.005), interval: 0.005, repeats: true) { [weak self] t in
            nonisolated(unsafe) let timer = t
            MainActor.assumeIsolated {
                guard let self, let w = self.window,
                      let b = w._backend as? WaylandWindowBackend, let s = b.surface, s.frameCount > 0 else { return }
                timer.invalidate()
                report("frame \(Int(w.frame.width)) \(Int(w.frame.height))")
            }
        }
        RunLoop.current.add(t, forMode: .common)
    }

    func windowDidResize(_ notification: Notification) {
        guard let w = window else { return }
        report("resized \(Int(w.frame.width)) \(Int(w.frame.height))")
    }

    func windowWillClose(_ notification: Notification) {
        report("closed")
        exit(0)
    }
}

let controller = Controller()
NSApplication.shared.delegate = controller
NSApplication.shared.run()
