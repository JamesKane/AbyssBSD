// SPDX-License-Identifier: BSD-2-Clause
//
// The strip above TextEdit's ruler: the four alignment buttons of Jaguar's
// (left, centre, justified, right), each 28 by 24 with a 1-point grey
// border, the chosen one pressed in. The rest of Jaguar's strip (the line
// spacing fields, the lock buttons, the tab-type buttons) is not built:
// "ruler-lite" (PHASE5 §2). The buttons send the text view's alignment
// actions up the responder chain, as the Format menu's items do.

import AppKit
import Foundation

@MainActor
final class TextEditRulerAccessory: NSView {
    static let height: CGFloat = 32

    private final class AlignButton: NSControl {
        let action_: String
        let kind: NSTextAlignment
        var chosen = false { didSet { needsDisplay = true } }
        private var pressed = false { didSet { needsDisplay = true } }
        init(frame: NSRect, alignment: NSTextAlignment, action: String) {
            kind = alignment; action_ = action
            super.init(frame: frame)
        }
        required init?(coder: NSCoder) { fatalError("not coded") }
        override var isFlipped: Bool { true }

        /// Grey levels down a button's 24 rows, measured from `texteditor`: the top and
        /// bottom rows are the border.
        private static let unchosenRows: [UInt8] = [0x82, 0xfd, 0xf0, 0xdc, 0xe3, 0xe6, 0xe9, 0xeb, 0xec, 0xed, 0xef, 0xf0,
                                                    0xf1, 0xf3, 0xf4, 0xf5, 0xf6, 0xf8, 0xfa, 0xfd, 0xff, 0xfe, 0xf1, 0x82]
        private static let chosenRows: [UInt8] = [0x4b, 0xba, 0xb0, 0x8e, 0x91, 0x94, 0x99, 0x9d, 0xa0, 0xa3, 0xa4, 0xa5,
                                                  0xa8, 0xaa, 0xad, 0xaf, 0xb3, 0xb7, 0xbb, 0xc0, 0xc6, 0xcc, 0xd1, 0x55]
        /// Where each of the six lines of the icon starts and ends, from the button's left border.
        private func lineExtents() -> [(Int, Int)] {
            switch kind {
            case .center: [(10, 19), (6, 23), (9, 20), (7, 22), (10, 19), (6, 23)]
            case .justified: Array(repeating: (6, 23), count: 6)
            case .right: [(6, 23), (10, 23), (7, 23), (9, 23), (6, 23), (10, 23)]
            default: [(6, 19), (6, 23), (6, 20), (6, 22), (6, 19), (6, 23)]
            }
        }

        override func draw(_ dirtyRect: NSRect) {
            guard let c = NSGraphicsContext.current?.cgContext else { return }
            let rows = chosen || pressed ? Self.chosenRows : Self.unchosenRows
            func grey(_ v: Int) -> CGColor { CGColor(gray: CGFloat(max(0, min(255, v))) / 255, alpha: 1) }
            let width = Int(bounds.width)
            for row in 0..<24 {
                let base = Int(rows[row])
                for col in 0..<width {
                    var v = base
                    if row == 0 || row == 23 { /* the border keeps the row's own level */ }
                    else if col == 0 { v = chosen || pressed ? 0x54 : 0x83 }
                    else if col == 28 { v = 0x83 }
                    else if chosen || pressed {
                        if col == 1 || col == 27 { v -= 0x0E }
                    } else {
                        switch col { case 1: v -= 0x16; case 2: v -= 6; case 3: v -= 1
                                     case 25: v -= 1; case 26: v -= 6; case 27: v -= 0x13; default: break }
                    }
                    c.setFillColor(grey(v))
                    c.fill(CGRect(x: col, y: row, width: 1, height: 1))
                }
            }
            c.setFillColor(grey(0))
            for (i, e) in lineExtents().enumerated() {
                c.fill(CGRect(x: e.0, y: 6 + 2 * i, width: e.1 - e.0 + 1, height: 1))
            }
        }

        override func mouseDown(with event: NSEvent) { pressed = true }
        override func mouseUp(with event: NSEvent) {
            pressed = false
            if bounds.contains(convert(event.locationInWindow, from: nil)) {
                _ = NSApplication.shared.sendAction(Selector(action_), to: nil, from: self)
            }
        }
    }

    private var buttons: [AlignButton] = []
    private weak var textView: NSTextView?
    private var observer: (any NSObjectProtocol)?

    init(textView: NSTextView) {
        self.textView = textView
        super.init(frame: NSRect(x: 0, y: 0, width: 200, height: Self.height))
        let specs: [(NSTextAlignment, String)] = [(.left, "alignLeft:"), (.center, "alignCenter:"),
                                                  (.justified, "alignJustified:"), (.right, "alignRight:")]
        for (i, spec) in specs.enumerated() {
            // Each button has its left border; the last has the right one too.
            let b = AlignButton(frame: NSRect(x: 2 + CGFloat(i) * 28, y: 2, width: i == 3 ? 29 : 28, height: 24), alignment: spec.0, action: spec.1)
            addSubview(b)
            buttons.append(b)
        }
        observer = NotificationCenter.default.addObserver(forName: NSTextView.didChangeSelectionNotification, object: textView,
                                                          queue: nil) { [weak self] _ in
            MainActor.assumeIsolated { self?.sync() }
        }
        sync()
    }
    required init?(coder: NSCoder) { fatalError("not coded") }

    isolated deinit { if let observer { NotificationCenter.default.removeObserver(observer) } }
    override var isFlipped: Bool { true }

    /// The button for the alignment of the paragraph the selection starts in is pressed in.
    func sync() {
        guard let tv = textView, let s = tv.textStorage else { return }
        let at = min(tv.selectedRange.location, max(0, s.length - 1))
        let style = (s.length > 0 ? unsafe s.attribute(.paragraphStyle, at: at, effectiveRange: nil) : tv.typingAttributes[.paragraphStyle]) as? NSParagraphStyle
        let a = style?.alignment ?? .left
        for b in buttons { b.chosen = b.kind == (a == .natural ? .left : a) }
    }
}
