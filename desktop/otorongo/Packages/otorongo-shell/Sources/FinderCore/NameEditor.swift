// SPDX-License-Identifier: BSD-2-Clause
//
// A name typed over, in the window or on the desktop: Return or going
// elsewhere keeps it, Escape leaves the old one. **Composed** (no reference
// shows a name being edited).

@_spi(Otorongo) import AppKit

@MainActor
package final class NameEditor: NSTextField {
    private var finished: ((String?) -> Void)?

    /// Over `frame` of `host`, holding `name` selected. `done` is told the
    /// name typed, or nil if it was given up.
    package static func begin(_ name: String, in frame: NSRect, of host: NSView,
                              done: @escaping (String?) -> Void) -> NameEditor {
        let editor = NameEditor(frame: frame)
        editor.font = .systemFont(ofSize: 12)
        editor.stringValue = name
        // Left as shown, there is nothing to rename: what is shown isn't
        // always the file's name.
        editor.finished = { typed in done(typed == name ? nil : typed) }
        host.addSubview(editor)
        _ = host.window?.makeFirstResponder(editor)
        editor.selectText(nil)
        return editor
    }

    private func finish(_ name: String?) {
        guard let done = finished else { return }
        finished = nil
        let host = superview
        if window?.firstResponder === self { _ = window?.makeFirstResponder(host) }
        removeFromSuperview()
        host?.needsDisplay = true
        done(name)
    }

    /// Leave it as it is, saying nothing: what it stood over has gone.
    package func abandon() {
        finished = nil
        if window?.firstResponder === self { _ = window?.makeFirstResponder(superview) }
        removeFromSuperview()
    }

    package override func keyDown(with event: NSEvent) {
        switch event.charactersIgnoringModifiers {
        case "\u{1b}":
            finish(nil)
        case "\r", "\u{3}", "\t":
            super.keyDown(with: event)
            finish(stringValue)
        default:
            super.keyDown(with: event)
        }
    }

    package override func resignFirstResponder() -> Bool {
        let resigned = super.resignFirstResponder()
        if resigned { finish(stringValue) }
        return resigned
    }
}
