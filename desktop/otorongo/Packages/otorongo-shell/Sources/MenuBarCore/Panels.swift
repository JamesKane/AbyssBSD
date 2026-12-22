// SPDX-License-Identifier: BSD-2-Clause
//
// The system menu's two panels (PHASE4 S2.5). Both are ordinary windows of
// the shell's, which the WindowServer never makes the application in front.
//
// About This Computer follows the layout verified against `aboutgui` in
// Phase 3 (RefCheckApp's scene), with Otorongo's own words and this
// machine's figures. Where Jaguar has its Mac OS X logo there is our mark
// (the owner's panther head), the X's size and place: 100 points square,
// 14 down, in the middle (the X spans 94-193 across and 14-138 down in
// `aboutgui`'s content). Under it, where "Mac OS X" is, the name.
// More Info… starts System Profiler, as Jaguar's starts Apple System Profiler
// (backlog D42).
//
// Log Out asks first, in a small titled panel: Jaguar's is a borderless
// alert, which AppKit can't draw yet (a recorded deviation). Its words are
// from memory, unverified.

@_spi(Otorongo) import AppKit
@_spi(Otorongo) import Appearance

/// A content view with a top-left origin.
private final class Sheet: NSView {
    override var isFlipped: Bool { true }
}

/// Otorongo's mark, from the theme; nothing if the theme has none.
@MainActor
final class AboutMarkView: NSView {
    override var isFlipped: Bool { true }
    override func draw(_ dirtyRect: NSRect) {
        guard let c = NSGraphicsContext.current?.cgContext, let m = Appearance.mark(points: bounds.height) else { return }
        // The context is flipped like the view; draw the picture upright.
        c.saveGState()
        c.translateBy(x: 0, y: bounds.height); c.scaleBy(x: 1, y: -1)
        c.draw(m, in: CGRect(origin: .zero, size: bounds.size))
        c.restoreGState()
    }
}

@MainActor
private func label(_ text: String, size: CGFloat = 13, in view: NSView, _ frame: NSRect) {
    let field = NSTextField(frame: frame)
    field.isEditable = false
    field.isSelectable = false
    field.isBezeled = false
    field.drawsBackground = false
    field.alignment = .center
    field.stringValue = text
    field.font = NSFont.systemFont(ofSize: size)
    view.addSubview(field)
}

/// The labels' text, top to bottom (tests).
@MainActor
func texts(of window: NSWindow) -> [String] {
    (window.contentView?.subviews ?? []).compactMap { ($0 as? NSTextField)?.stringValue }
}

/// What More Info… does, for its button's target.
@Responder
@MainActor
public final class MoreInfoTarget: NSObject {
    private let run: () -> Void
    public init(_ run: @escaping () -> Void) { self.run = run; super.init() }
    @IBAction public func moreInfoPressed(_ sender: Any?) { run() }
}

@MainActor
package enum AboutPanel {
    /// The panel; More Info… calls `moreInfo`'s action (the panel doesn't hold it: its maker does).
    package static func make(_ info: ComputerInfo, moreInfo: MoreInfoTarget? = nil) -> NSPanel {
        let content = NSRect(x: 0, y: 0, width: 287, height: 314)
        let panel = NSPanel(contentRect: content, styleMask: [.titled, .closable], backing: .buffered, defer: false)
        panel.title = "About This Computer"
        panel.isReleasedWhenClosed = false
        let view = Sheet(frame: content)
        panel.contentView = view
        func row(_ text: String, y: CGFloat, height: CGFloat, size: CGFloat = 13) {
            label(text, size: size, in: view, NSRect(x: 4, y: y, width: content.width - 8, height: height))
        }
        view.addSubview(AboutMarkView(frame: NSRect(x: 94, y: 14, width: 100, height: 100)))
        row("Otorongo", y: 116, height: 36, size: 28)
        row(info.system, y: 184, height: 13, size: 10)
        row("Memory: \(info.memoryMB) MB", y: 207, height: 17)
        row(info.processor, y: 224, height: 17, size: 10)
        row("\u{00A9} 2026 James R Kane", y: 291, height: 14, size: 10)
        let more = NSButton(title: "More Info\u{2026}", target: moreInfo, action: Selector("moreInfoPressed:"))
        more.frame = NSRect(x: 87, y: 251, width: 114, height: 32)
        more.isEnabled = moreInfo != nil
        view.addSubview(more)
        panel.center()
        return panel
    }
}

/// What ends the session, and the question asked first. Log Out's words are Jaguar's; the others follow them.
package enum EndingQuestion: CaseIterable {
    case logOut, restart, shutDown

    /// The panel's title, and its button's.
    var title: String {
        switch self {
        case .logOut: "Log Out"
        case .restart: "Restart"
        case .shutDown: "Shut Down"
        }
    }

    var lines: [String] {
        switch self {
        case .logOut: ["Are you sure you want to quit all applications and", "log out now?"]
        case .restart: ["Are you sure you want to quit all applications and", "restart the computer now?"]
        case .shutDown: ["Are you sure you want to quit all applications and", "shut down the computer now?"]
        }
    }
}

/// The question before the session ends, and what its buttons do.
@Responder
@MainActor
final class EndingPanelController: NSObject {
    let panel: NSPanel
    let cancel: NSButton
    let confirm: NSButton
    private let act: () -> Void

    init(_ question: EndingQuestion, act: @escaping () -> Void) {
        self.act = act
        let content = NSRect(x: 0, y: 0, width: 420, height: 110)
        panel = NSPanel(contentRect: content, styleMask: [.titled], backing: .buffered, defer: false)
        panel.title = question.title
        panel.isReleasedWhenClosed = false
        let view = Sheet(frame: content)
        panel.contentView = view
        for (i, line) in question.lines.enumerated() {
            label(line, in: view, NSRect(x: 16, y: 18 + CGFloat(i) * 18, width: 388, height: 17))
        }
        cancel = NSButton(title: "Cancel", target: nil, action: nil)
        cancel.frame = NSRect(x: 214, y: 66, width: 90, height: 32)
        cancel.keyEquivalent = "\u{1B}"
        confirm = NSButton(title: question.title, target: nil, action: nil)
        confirm.frame = NSRect(x: 312, y: 66, width: 94, height: 32)
        confirm.keyEquivalent = "\r"
        view.addSubview(cancel)
        view.addSubview(confirm)
        super.init()
        cancel.target = self
        cancel.action = Selector("cancelPressed:")
        confirm.target = self
        confirm.action = Selector("confirmPressed:")
        panel.center()
    }

    @IBAction func cancelPressed(_ sender: Any?) { panel.orderOut(nil) }

    @IBAction func confirmPressed(_ sender: Any?) {
        panel.orderOut(nil)
        act()
    }
}

/// The panels the system menu opens, each made once and shown again.
@MainActor
package final class SystemPanels {
    private let info: () -> ComputerInfo
    private let endings: [EndingQuestion: () -> Void]
    private let lockScreen: () -> Void
    private let preferences: () -> Void
    private let moreInfo: MoreInfoTarget
    private(set) var about: NSPanel?
    private(set) var endingControllers: [EndingQuestion: EndingPanelController] = [:]

    package init(info: @escaping () -> ComputerInfo = ComputerInfo.current, logOut: @escaping () -> Void,
                         restart: @escaping () -> Void = {}, shutDown: @escaping () -> Void = {},
                         lockScreen: @escaping () -> Void = {}, preferences: @escaping () -> Void = {},
                         moreInfo: @escaping () -> Void = {}) {
        self.info = info
        endings = [.logOut: logOut, .restart: restart, .shutDown: shutDown]
        self.lockScreen = lockScreen
        self.preferences = preferences
        self.moreInfo = MoreInfoTarget(moreInfo)
    }

    package func run(_ command: SystemCommand) {
        switch command {
        case .aboutThisComputer:
            let panel = about ?? AboutPanel.make(info(), moreInfo: moreInfo)
            about = panel
            panel.makeKeyAndOrderFront(nil)
        case .systemPreferences:
            preferences()
        case .lockScreen:
            lockScreen()
        case .logOut: ask(.logOut)
        case .restart: ask(.restart)
        case .shutDown: ask(.shutDown)
        }
    }

    private func ask(_ question: EndingQuestion) {
        // One question at a time.
        for (other, c) in endingControllers where other != question { c.panel.orderOut(nil) }
        let controller = endingControllers[question] ?? EndingPanelController(question, act: endings[question] ?? {})
        endingControllers[question] = controller
        controller.panel.makeKeyAndOrderFront(nil)
    }
}
