// SPDX-License-Identifier: BSD-2-Clause
//
// The Finder's questions and notices: Jaguar's alert, as `logout` and
// `shutdownwindow-1` show it, measured from `logout`: 417 wide, a blank
// title bar, the icon at the left, the message in bold with its smaller line
// under it, and the buttons at the lower right. AppKit has no NSAlert yet,
// so this stands in for it. refcheck/finder-composed.md.

@_spi(Otorongo) import AppKit
@_spi(Otorongo) import Appearance
@_spi(Otorongo) import OtoText

@Responder
@MainActor
final class FinderAlert: NSObject {
    let panel: NSPanel
    let confirm: NSButton
    private(set) var cancel: NSButton?
    let message: String
    private let confirmed: (() -> Void)?
    private var onClose: (@MainActor (FinderAlert) -> Void)?

    /// The content's width, and its height where the words fit as Jaguar's
    /// do; each line more of them adds to it.
    static let width: CGFloat = 417
    private static let height: CGFloat = 128
    /// Where the words start, and the room they have.
    private static let textX: CGFloat = 104
    private static let textWidth: CGFloat = 293
    private static let icon = NSRect(x: 17, y: 14, width: 54, height: 54)

    /// With `confirmed` nil, a thing to be told, with OK alone.
    init(_ message: String, detail: String = "", confirm title: String = "OK",
         confirmed: (() -> Void)? = nil, onClose: @escaping @MainActor (FinderAlert) -> Void) {
        self.message = message
        self.confirmed = confirmed
        self.onClose = onClose
        let lines = Self.lines(message, size: 13, bold: true)
        let under = Self.lines(detail, size: 11, bold: false)
        // Two lines of each is Jaguar's own panel.
        let height = Self.height + CGFloat(max(lines.count - 2, 0)) * 17 + CGFloat(max(under.count - 2, 0)) * 14
        panel = NSPanel(contentRect: NSRect(x: 0, y: 0, width: Self.width, height: height),
                        styleMask: [.titled], backing: .buffered, defer: false)
        panel.isReleasedWhenClosed = false
        // The default button's visible edge 21 in from the window's.
        self.confirm = NSButton(frame: NSRect(x: 303, y: 12, width: 99, height: 32))
        super.init()
        let content = panel.contentView!
        let picture = NSImageView(frame: NSRect(x: Self.icon.minX, y: height - Self.icon.maxY,
                                                width: Self.icon.width, height: Self.icon.height))
        picture.image = NSImage(themeIcon: "dock.icon.finder", size: Self.icon.size)
        content.addSubview(picture)
        /// `top` is the line's baseline, from the content's top.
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
        let button = self.confirm
        button.title = title
        button.bezelStyle = .rounded
        button.keyEquivalent = "\r"
        button.target = self
        button.action = Selector("accept:")
        content.addSubview(button)
        if confirmed != nil {
            let no = NSButton(frame: NSRect(x: 211, y: 12, width: 90, height: 32))
            no.title = "Cancel"
            no.bezelStyle = .rounded
            no.keyEquivalent = "\u{1b}"
            no.target = self
            no.action = Selector("refuse:")
            content.addSubview(no)
            cancel = no
        }
        panel.center()
    }

    /// `text` broken at its spaces to the words' room.
    static func lines(_ text: String, size: CGFloat, bold: Bool) -> [String] {
        var lines: [String] = []
        var line = ""
        for word in text.split(separator: " ") {
            let longer = line.isEmpty ? String(word) : line + " " + word
            if !line.isEmpty,
               Shaper.shape(longer, size: size, fonts: Appearance.fonts(.interface, bold: bold)).width > textWidth {
                lines.append(line)
                line = String(word)
            } else {
                line = longer
            }
        }
        if !line.isEmpty { lines.append(line) }
        return lines
    }

    func show() { panel.makeKeyAndOrderFront(nil) }

    private func close() {
        panel.orderOut(nil)
        let done = onClose
        onClose = nil
        done?(self)
    }

    @IBAction func accept(_ sender: Any?) {
        let then = confirmed
        close()
        then?()
    }

    @IBAction func refuse(_ sender: Any?) { close() }
}
