// SPDX-License-Identifier: BSD-2-Clause
//
// The Finder's questions: a panel with its words and one or two buttons.
// AppKit has no NSAlert yet, so this stands in for it. **Composed:** no
// 10.2 reference shows these (REFERENCE-SCREENS §5).

@_spi(Otorongo) import AppKit

@Responder
@MainActor
final class FinderAlert: NSObject {
    let panel: NSPanel
    let confirm: NSButton
    private(set) var cancel: NSButton?
    let message: String
    private let confirmed: (() -> Void)?
    private var onClose: (@MainActor (FinderAlert) -> Void)?

    /// With `confirmed` nil, a thing to be told, with OK alone.
    init(_ message: String, detail: String = "", confirm title: String = "OK",
                 confirmed: (() -> Void)? = nil, onClose: @escaping @MainActor (FinderAlert) -> Void) {
        self.message = message
        self.confirmed = confirmed
        self.onClose = onClose
        let size = NSSize(width: 420, height: 130)
        panel = NSPanel(contentRect: NSRect(origin: .zero, size: size), styleMask: [.titled],
                        backing: .buffered, defer: false)
        panel.isReleasedWhenClosed = false
        confirm = NSButton(frame: NSRect(x: size.width - 100, y: 14, width: 84, height: 32))
        super.init()
        let content = panel.contentView!
        func words(_ text: String, _ y: CGFloat, _ height: CGFloat, bold: Bool) {
            let label = NSTextField(labelWithString: text)
            label.font = bold ? .boldSystemFont(ofSize: 13) : .systemFont(ofSize: 11)
            label.frame = NSRect(x: 20, y: y, width: size.width - 40, height: height)
            content.addSubview(label)
        }
        // Two lines for a long message, broken at a space.
        let lines = Self.broken(message, at: 56)
        for (n, line) in lines.prefix(2).enumerated() { words(line, 96 - CGFloat(n) * 18, 18, bold: true) }
        if !detail.isEmpty { words(detail, 58, 16, bold: false) }
        confirm.title = title
        confirm.bezelStyle = .rounded
        confirm.keyEquivalent = "\r"
        confirm.target = self
        confirm.action = Selector("accept:")
        content.addSubview(confirm)
        if confirmed != nil {
            let button = NSButton(frame: NSRect(x: size.width - 190, y: 14, width: 84, height: 32))
            button.title = "Cancel"
            button.bezelStyle = .rounded
            button.keyEquivalent = "\u{1b}"
            button.target = self
            button.action = Selector("refuse:")
            content.addSubview(button)
            cancel = button
        }
    }

    static func broken(_ text: String, at width: Int) -> [String] {
        var lines: [String] = []
        var line = ""
        for word in text.split(separator: " ") {
            if !line.isEmpty, line.count + word.count + 1 > width {
                lines.append(line)
                line = ""
            }
            line += (line.isEmpty ? "" : " ") + word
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
