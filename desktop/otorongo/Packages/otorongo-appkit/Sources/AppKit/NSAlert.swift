// SPDX-License-Identifier: BSD-2-Clause
//
// NSAlert (PHASE4 S5), from Apple's public documentation, laid out as the
// Finder's alert is: Jaguar's, as `logout` and `shutdownwindow-1` show it,
// measured from `logout` (refcheck/finder-composed.md): 417 wide, a blank
// title bar, the icon (54) at 17, 14, the words from 104, the message in
// bold 13 with its smaller line (11) under it, and the buttons at the lower
// right, the default 99 wide and the others 90.
//
// There: `messageText`, `informativeText`, `alertStyle`, `icon` (nil
// restoring the default), `addButton(withTitle:)` and `buttons` (the
// first the default, answering Return; "Cancel" answering Escape;
// "Don't Save", when it isn't the first, answering Command-D; the tags
// being the responses, 1000 on), `window` (an NSPanel), `layout()` and
// `runModal()`.
//
// **Not there**, and so recorded: `init(error:)`, `accessoryView`, the suppression button, the help
// button and `delegate`. The three styles look alike (the page says
// informational and warning do; critical's difference is **unverified**).
// With no icon set, the picture is the generic application's: this AppKit
// has no application icon yet (Apple's page says the application's).
// **Unverified:** the width of a button beyond the two Jaguar shows (a
// longer title widens it), and the raw values of the styles.

@_spi(Otorongo) internal import Appearance
@_spi(Otorongo) internal import OtoText

#if OTO_OBJC
@objc(NSAlert) @objcMembers
#endif
@Responder
@MainActor
public final class NSAlert: NSObject {
    public override init() { super.init() }

    public var messageText = "" { didSet { _panel = nil } }
    /// Not nil, as the page says.
    public var informativeText = "" { didSet { _panel = nil } }
    public var alertStyle: NSAlert.Style = .warning

    /// The custom picture, or the default one when nil.
    public var icon: NSImage! { didSet { _panel = nil } }

    public private(set) var buttons: [NSButton] = []

    private var _panel: NSPanel?

    /// Add a button to the left of those there are. The first answers
    /// Return, "Cancel" Escape, and "Don't Save" Command-D unless it is the
    /// first. Its tag is its response: `alertFirstButtonReturn` and on.
    @discardableResult
    public func addButton(withTitle title: String) -> NSButton {
        let button = NSButton(frame: .zero)
        button.title = title
        button.bezelStyle = .rounded
        button.tag = NSApplication.ModalResponse.alertFirstButtonReturn.rawValue + buttons.count
        button.target = self
        button.action = Selector("answer:")
        if buttons.isEmpty {
            button.keyEquivalent = "\r"
        } else if title == "Cancel" {
            button.keyEquivalent = "\u{1b}"
        } else if title == "Don't Save" || title == "Don\u{2019}t Save" {
            button.keyEquivalent = "d"
            button.keyEquivalentModifierMask = .command
        }
        buttons.append(button)
        _panel = nil
        return button
    }

    @IBAction func answer(_ sender: Any?) {
        // Only the alert whose loop it is has a loop to end.
        // The panel it runs in, which is kept though the alert is changed
        // meanwhile (the change shows the next time it is laid out).
        guard let button = sender as? NSButton, let panel = running else { return }
        let response = NSApplication.ModalResponse(rawValue: button.tag)
        if let parent = panel.sheetParent { return parent.endSheet(panel, returnCode: response) }
        guard NSApplication.shared.modalWindow === panel else { return }
        NSApplication.shared.stopModal(withCode: response)
    }

    /// The alert's panel, laid out.
    public var window: NSWindow {
        layout()
        return _panel!
    }

    /// Lay the panel out now, as Apple's page says; it is otherwise done
    /// before display. Laying out again after a change makes the panel anew.
    public func layout() {
        guard _panel == nil else { return }
        if buttons.isEmpty { addButton(withTitle: "OK") }
        let lines = Self.lines(messageText, size: 13, bold: true)
        let under = Self.lines(informativeText, size: 11, bold: false)
        // Two lines of each is Jaguar's own panel.
        let height = Self.height + CGFloat(max(lines.count - 2, 0)) * 17 + CGFloat(max(under.count - 2, 0)) * 14
        // Right to left from 21 in from the edge, 2 between.
        let widths = buttons.enumerated().map { i, b in
            max(i == 0 ? 99 : 90, Self.measure(b.title, size: 13, bold: false) + 28)
        }
        let width = max(Self.width, widths.reduce(CGFloat(36)) { $0 + $1 + 2 })
        let panel = NSPanel(contentRect: NSRect(x: 0, y: 0, width: width, height: height),
                            styleMask: [.titled], backing: .buffered, defer: false)
        panel.isReleasedWhenClosed = false
        let content = panel.contentView!
        let picture = NSImageView(frame: NSRect(x: Self.icon.minX, y: height - Self.icon.maxY,
                                                width: Self.icon.width, height: Self.icon.height))
        picture.image = icon ?? NSImage(themeIcon: "dock.icon.genericApp", size: Self.icon.size)
        content.addSubview(picture)
        /// `baseline` is the line's, from the content's top.
        func words(_ text: String, baseline: CGFloat, size: CGFloat, bold: Bool) {
            let label = NSTextField(labelWithString: text)
            label.font = bold ? .boldSystemFont(ofSize: size) : .systemFont(ofSize: size)
            label.frame = NSRect(x: Self.textX - 2, y: height - baseline - 4, width: Self.textWidth + 6,
                                 height: size + 4)
            content.addSubview(label)
        }
        for (n, line) in lines.enumerated() { words(line, baseline: 26 + CGFloat(n) * 17, size: 13, bold: true) }
        let first = 64 + CGFloat(max(lines.count - 2, 0)) * 17
        for (n, line) in under.enumerated() { words(line, baseline: first + CGFloat(n) * 14, size: 11, bold: false) }
        // The default's visible edge is 21 in from the window's.
        var right = width - 15
        for (i, button) in buttons.enumerated() {
            button.frame = NSRect(x: right - widths[i], y: 12, width: widths[i], height: 32)
            content.addSubview(button)
            right -= widths[i] + 2
        }
        panel.center()
        _panel = panel
    }

    /// Show the alert as an app-modal dialog and answer the response of the
    /// button pressed (`alertFirstButtonReturn` for the first), or what
    /// stopped the loop another way.
    @discardableResult
    public func runModal() -> NSApplication.ModalResponse {
        let panel = window
        running = panel
        defer { running = nil }
        return NSApplication.shared.runModal(for: panel)
    }

    /// Show the alert as a sheet hanging from `window`; `handler` hears the response of the
    /// button pressed.
    public func beginSheetModal(for window: NSWindow, completionHandler handler: ((NSApplication.ModalResponse) -> Void)? = nil) {
        let panel = self.window
        running = panel
        window.beginSheet(panel) { [weak self] response in
            self?.running = nil
            handler?(response)
        }
    }

    /// The panel being run, if it is.
    private weak var running: NSWindow?

    // MARK: Layout

    private static let width: CGFloat = 417
    private static let height: CGFloat = 128
    private static let textX: CGFloat = 104
    private static let textWidth: CGFloat = 293
    private static let icon = NSRect(x: 17, y: 14, width: 54, height: 54)

    private static func measure(_ text: String, size: CGFloat, bold: Bool) -> CGFloat {
        Shaper.shape(text, size: size, fonts: Appearance.fonts(.interface, bold: bold)).width
    }

    /// `text` broken at its spaces to the words' room.
    static func lines(_ text: String, size: CGFloat, bold: Bool) -> [String] {
        var lines: [String] = []
        var line = ""
        for word in text.split(separator: " ") {
            let longer = line.isEmpty ? String(word) : line + " " + word
            if !line.isEmpty, measure(longer, size: size, bold: bold) > Self.textWidth {
                lines.append(line)
                line = String(word)
            } else {
                line = longer
            }
        }
        if !line.isEmpty { lines.append(line) }
        return lines
    }
}
