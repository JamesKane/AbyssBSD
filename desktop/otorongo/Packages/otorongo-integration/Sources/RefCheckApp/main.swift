// SPDX-License-Identifier: BSD-2-Clause
//
// RefCheckApp: real AppKit windows for the live reference checks of PHASE3
// P3.10. `otorongo-refcheck` runs it through `oto-livescene --app`, which
// places each window at its reference's frame (remembered places) and
// captures the screen. `--scene <reference id>` picks the screen:
//
//   aboutgui      About This Mac: an NSPanel (closable only, so the other
//                 lights are disabled and there is no grow box) with labels
//                 and a "More Info…" push button
//   appearance-1  radio buttons, a separator NSBox and an NSPopUpButton
//   openfile      Cancel and a disabled Open push button, a focused text field
//                 (its halo is the Open panel's own, `focusring.outside`,
//                 NSOpenPanel's in Phase 5: not judged here)
//   keyboard-1    a focused text field with its text selected, on a tab pane
//   font-1        a text field
//   display-1     checkboxes on a tab pane
//   power-1       a ticked slider, a checkbox and a push button on a tab pane
//   toolbar       menu-1's toolbar: System Preferences, its items stand-ins
//                 (icons and labels aren't judged: PHASE4 S5.4)
//   scroll-v      an NSScrollView whose vertical bar is filemanager-2's
//   scroll-h      one whose horizontal bar is openfile's
//                 (only the bar is judged: PHASE4 S5.2)
//
// Rectangles are the references' own (canvas pixels, top-left origin), as in
// the Phase 1 scene recipes, so a control lands exactly on its reference
// crop. Where a reference's window has a background AppKit does not make yet
// (a tab pane: NSTabView is Phase 5; the Open panel's dialog pinstripe), a
// stand-in view draws that Appearance part, as the Phase 1 recipe did.

import Foundation
@_spi(Otorongo) import AppKit
@_spi(Otorongo) import Appearance

/// A content view with a top-left origin, so reference rectangles go in
/// as they are.
final class Canvas: NSView {
    override var isFlipped: Bool { true }
}

/// A stand-in background: one Appearance part over its whole frame.
final class PartView: NSView {
    let part: String
    init(_ part: String, frame: NSRect) { self.part = part; super.init(frame: frame) }
    required init?(coder: NSCoder) { nil }
    override func draw(_ dirtyRect: NSRect) {
        guard let c = NSGraphicsContext.current?.cgContext else { return }
        try? Appearance.drawPart(part, in: CGRect(origin: .zero, size: bounds.size), context: c)
    }
}

/// One window of a scene, at `frame` (x, y, w, h; the title bar included).
@MainActor final class Scene {
    let window: NSWindow
    let canvas: Canvas
    let origin: NSPoint
    /// What the window holds only weakly.
    var keep: AnyObject?

    init(_ title: String, frame f: [CGFloat], style: NSWindow.StyleMask, panel: Bool = false) {
        let content = NSRect(x: 0, y: 0, width: f[2], height: f[3] - 23)
        window = panel ? NSPanel(contentRect: content, styleMask: style, backing: .buffered, defer: false)
                       : NSWindow(contentRect: content, styleMask: style, backing: .buffered, defer: false)
        window.title = title
        canvas = Canvas(frame: content)
        window.contentView = canvas
        origin = NSPoint(x: f[0], y: f[1] + 23)
    }

    /// `r` (reference pixels) in the canvas.
    func local(_ r: [CGFloat]) -> NSRect {
        NSRect(x: r[0] - origin.x, y: r[1] - origin.y, width: r[2], height: r[3])
    }

    @discardableResult func add<V: NSView>(_ v: V, _ r: [CGFloat]) -> V {
        v.frame = local(r)
        canvas.addSubview(v)
        return v
    }

    @discardableResult func button(_ title: String, _ r: [CGFloat], enabled: Bool = true) -> NSButton {
        let b = NSButton(title: title, target: nil, action: nil)
        b.isEnabled = enabled
        return add(b, r)
    }

    @discardableResult func box(_ kind: String, _ r: [CGFloat], on: Bool) -> NSButton {
        let b = kind == "radio" ? NSButton(radioButtonWithTitle: "", target: nil, action: nil)
                                : NSButton(checkboxWithTitle: "", target: nil, action: nil)
        b.state = on ? .on : .off
        return add(b, r)
    }

    func label(_ s: String, _ r: [CGFloat], size: CGFloat = 13) {
        let t = NSTextField(frame: .zero)
        t.isEditable = false; t.isSelectable = false; t.isBezeled = false; t.drawsBackground = false
        t.stringValue = s
        t.font = NSFont.systemFont(ofSize: size)
        add(t, r)
    }
}

/// `menu-1`'s toolbar items, with blank squares for Apple's icons.
@MainActor final class Preferences: NSObject, NSToolbarDelegate {
    static let names = ["Show All", "|", "Displays", "Sound", "Network", "Startup Disk"]

    func toolbarDefaultItemIdentifiers(_ toolbar: NSToolbar) -> [NSToolbarItem.Identifier] {
        Self.names.map { $0 == "|" ? .separator : NSToolbarItem.Identifier($0) }
    }

    func toolbar(_ toolbar: NSToolbar, itemForItemIdentifier identifier: NSToolbarItem.Identifier,
                 willBeInsertedIntoToolbar flag: Bool) -> NSToolbarItem? {
        let item = NSToolbarItem(itemIdentifier: identifier)
        item.label = identifier.rawValue
        item.autovalidates = false
        let image = NSImage(size: NSSize(width: 32, height: 32))
        image.lockFocus()
        NSColor(calibratedWhite: 0.5, alpha: 1).setFill()
        NSRect(x: 2, y: 2, width: 28, height: 28).fill()
        image.unlockFocus()
        item.image = image
        return item
    }
}

/// A scroll view at `r` with one bar, over a document `size` scrolled to
/// `origin`.
@MainActor func scroller(_ s: Scene, _ r: [CGFloat], size: NSSize, origin: NSPoint, vertical: Bool) {
    let scroll = s.add(NSScrollView(frame: .zero), r)
    scroll.hasVerticalScroller = vertical
    scroll.hasHorizontalScroller = !vertical
    scroll.documentView = Canvas(frame: NSRect(origin: .zero, size: size))
    scroll.contentView.scroll(to: origin)
    scroll.reflectScrolledClipView(scroll.contentView)
}

/// A tab view at `r` (its tabs' row included) with items called `labels`.
@MainActor @discardableResult func tabs(_ s: Scene, _ r: [CGFloat], _ labels: [String]) -> NSTabView {
    let tv = s.add(NSTabView(frame: .zero), r)
    for l in labels {
        let item = NSTabViewItem()
        item.label = l
        tv.addTabViewItem(item)
    }
    return tv
}

@MainActor func build(_ name: String) -> Scene? {
    switch name {
    case "timedate-1":
        let s = Scene("Date & Time", frame: [14, 0, 595, 527], style: [.titled, .closable, .miniaturizable])
        tabs(s, [34, 86, 553, 365], ["Date & Time", "Time Zone", "Network Time", "Menu Bar Clock"])
        let stepper = s.add(NSStepper(frame: .zero), [464, 154, 15, 24])
        stepper.autorepeat = false
        return s
    case "copying-1":
        // The installer's window: its progress bar, empty, 16 px of a 19-px part.
        let s = Scene("Install Mac OS X", frame: [90, 50, 620, 440], style: [.titled, .closable, .miniaturizable])
        let bar = s.add(NSProgressIndicator(frame: .zero), [276, 255, 405, 19])
        bar.doubleValue = 0
        return s
    case "toolbar":
        // 56 of the frame's height are the toolbar's, added below.
        let s = Scene("System Preferences", frame: [14, 0, 595, 244], style: [.titled, .closable, .miniaturizable])
        let delegate = Preferences()
        let toolbar = NSToolbar(identifier: "preferences")
        toolbar.delegate = delegate
        s.keep = delegate
        s.window.toolbar = toolbar
        return s
    case "scroll-v":
        // Unscrolled: 314 of 591 shows, a thumb of 147 six points along 282.
        let s = Scene("Scroll", frame: [0, 0, 643, 451], style: [.titled])
        scroller(s, [514, 99, 115, 314], size: NSSize(width: 100, height: 591),
                 origin: .zero, vertical: true)
        return s
    case "scroll-h":
        // 381 of 968 shows, at the end: a thumb of 135 at the end of 349.
        let s = Scene("Scroll", frame: [14, 0, 450, 373], style: [.titled])
        scroller(s, [41, 178, 381, 100], size: NSSize(width: 968, height: 85),
                 origin: NSPoint(x: 587, y: 0), vertical: false)
        return s
    case "aboutgui":
        let s = Scene("About This Mac", frame: [14, 0, 287, 337], style: [.titled, .closable], panel: true)
        s.label("Version 10.2", [124, 207, 80, 13], size: 10)
        s.label("Memory: 128 MB", [100, 230, 115, 17])
        s.label("Processor: PowerPC G3", [82, 247, 150, 17])
        s.label("™ & © Apple Computer, Inc. 1983-2002", [55, 314, 205, 14], size: 10)
        // Cocoa's 32-pt layout frame, the 23-px bezel centred in it.
        s.button("More Info…", [101, 274, 114, 32])
        return s
    case "appearance-1":
        let s = Scene("General", frame: [14, 0, 595, 481], style: [.titled, .closable, .miniaturizable])
        s.box("radio", [247, 217, 18, 17], on: false)
        s.box("radio", [247, 238, 18, 17], on: true)
        let sep = NSBox(frame: .zero)
        sep.boxType = .separator
        s.add(sep, [26, 200, 570, 1])
        let popup = NSPopUpButton(frame: .zero, pullsDown: false)
        popup.addItems(withTitles: ["Blue", "Graphite"])
        s.add(popup, [248, 95, 138, 23])
        return s
    case "openfile":
        let s = Scene("Open", frame: [14, 0, 450, 373], style: [.titled, .closable, .resizable], panel: true)
        s.add(PartView("pinstripe.panel", frame: .zero), [14, 23, 450, 350])
        s.button("Cancel", [272, 333, 82, 23])
        s.button("Open", [366, 333, 74, 23], enabled: false)
        let field = s.add(NSTextField(frame: .zero), [102, 298, 326, 22])
        s.window.initialFirstResponder = field
        return s
    case "keyboard-1":
        // A focused field with its text selected, and the focus halo.
        let s = Scene("Keyboard", frame: [14, 0, 595, 545], style: [.titled, .closable, .miniaturizable])
        tabs(s, [29, 91, 568, 439], ["Settings", "Full Keyboard Access"])
        let field = s.add(NSTextField(frame: .zero), [225, 245, 173, 22])
        field.stringValue = "Type here to test settings"
        s.window.initialFirstResponder = field
        return s
    case "font-1":
        let s = Scene("Font", frame: [6, 0, 300, 222], style: [.titled, .closable, .resizable])
        s.add(NSTextField(frame: .zero), [259, 48, 45, 23]).stringValue = "12"
        return s
    case "display-1":
        let s = Scene("Displays", frame: [14, 0, 595, 411], style: [.titled, .closable, .miniaturizable])
        tabs(s, [33, 94, 558, 303], ["Display", "Color"])
        s.box("checkbox", [276, 238, 18, 18], on: true)
        s.box("checkbox", [276, 301, 18, 18], on: false)
        return s
    case "power-1":
        let s = Scene("Energy Saver", frame: [14, 0, 595, 437], style: [.titled, .closable, .miniaturizable])
        tabs(s, [29, 92, 567, 299], ["Sleep", "Options"])
        let slider = NSSlider(value: 0.2, minValue: 0, maxValue: 1, target: nil, action: nil)
        slider.numberOfTickMarks = 16
        s.add(slider, [147, 168, 347, 25])
        s.box("checkbox", [64, 222, 18, 18], on: true)
        s.button("Screen Effects…", [444, 311, 120, 23])
        return s
    default:
        return nil
    }
}

@Responder
final class Controller: NSObject, NSApplicationDelegate {
    var scene: Scene?
    let name: String
    init(_ name: String) { self.name = name }

    func applicationDidFinishLaunching(_ notification: Notification) {
        guard let s = build(name) else {
            FileHandle.standardError.write(Data("RefCheckApp: no scene \(name)\n".utf8))
            exit(2)
        }
        scene = s
        s.window.makeKeyAndOrderFront(nil)
        if let r = s.window.initialFirstResponder { _ = s.window.makeFirstResponder(r) }
    }
}

var args = CommandLine.arguments.dropFirst()
var sceneName = "aboutgui"
while let a = args.popFirst() {
    if a == "--scene", let v = args.popFirst() { sceneName = v }
}
MainActor.assumeIsolated {
    let controller = Controller(sceneName)
    NSApplication.shared.delegate = controller
    withExtendedLifetime(controller) { NSApplication.shared.run() }
}
