// SPDX-License-Identifier: BSD-2-Clause
//
// One Terminal window: a shell on a pty, drawn in a grid, with a scroller
// (PHASE5 T5). The window is Jaguar's `commandprompt`: 503 by 366, 80 by 24
// cells of 10-point Monaco in a content area 488 wide beside a scroller whose
// foot makes room for the grow box. When the shell ends the window stays,
// saying "[Process completed]", as Jaguar's did.

@_spi(Otorongo) import AppKit
import Foundation
import TerminalEngine

@MainActor
public final class TerminalWindowController: NSWindowController {
    public let session: TerminalSession
    public let terminalView: TerminalView
    /// Called when the window is closed, so the application can forget it.
    public var onClose: ((TerminalWindowController) -> Void)?
    private var titleOverride: String?
    /// What the window does when its shell ends (Terminal Preferences).
    public var exitBehavior = ExitBehavior.keepOpen

    public init(session: TerminalSession = TerminalSession(), titleOverride: String? = nil) {
        self.session = session
        self.titleOverride = titleOverride
        terminalView = TerminalView(session: session)
        let scroll = NSScrollView(frame: NSRect(origin: .zero, size: .zero))
        scroll.hasVerticalScroller = true
        scroll.leavesRoomForGrowBox = true
        scroll.autoresizingMask = [.width, .height]
        scroll.borderType = .noBorder
        scroll.drawsBackground = true
        scroll.backgroundColor = .white
        let scrollerWidth = NSScroller.scrollerWidth(for: .regular, scrollerStyle: .legacy)
        let content = terminalView.contentSize(columns: 80, rows: 24)
        let contentRect = NSRect(x: 0, y: 0, width: content.width + scrollerWidth, height: content.height)
        let window = NSWindow(contentRect: contentRect, styleMask: [.titled, .closable, .miniaturizable, .resizable],
                              backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        scroll.frame = NSRect(origin: .zero, size: contentRect.size)
        window.contentView = scroll
        scroll.documentView = terminalView
        terminalView.autoresizingMask = [.width]
        window.initialFirstResponder = terminalView
        super.init(window: window)
        window.delegate = self
        window.title = titleOverride ?? "Terminal"
        session.onExit = { [weak self] status in self?.shellEnded(status) }
        let previous = session.onChange
        session.onChange = { [weak self] in previous?(); self?.updateTitle() }
        terminalView.fit()
    }
    public required init?(coder: NSCoder) { fatalError("not coded") }

    /// Run the user's shell.
    public func startShell(command: [String] = TerminalSession.defaultShell(), directory: String? = nil) throws {
        terminalView.fit()
        try session.start(command: command, directory: directory ?? NSHomeDirectory())
        updateTitle()
    }

    private func updateTitle() {
        guard titleOverride == nil else { return }
        let osc = session.screen.title
        let tty = session.ttyName.hasPrefix("/dev/") ? String(session.ttyName.dropFirst(5)) : session.ttyName
        window?.title = osc.isEmpty ? (tty.isEmpty ? "Terminal" : "Terminal \u{2014} \(tty)") : osc
    }

    private func shellEnded(_ status: Int32) {
        if exitBehavior.closes(status: status) { window?.close(); return }
        session.display(Array("\r\n[Process completed]".utf8))
    }

    public override func windowShouldClose(_ sender: NSWindow) -> Bool { true }

    public override func windowWillClose(_ notification: Notification) {
        session.close()
        onClose?(self)
    }

    public func windowDidResize(_ notification: Notification) { terminalView.fit() }
}
