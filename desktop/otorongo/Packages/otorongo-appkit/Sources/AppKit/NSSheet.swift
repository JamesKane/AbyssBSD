// SPDX-License-Identifier: BSD-2-Clause
//
// Sheets (PHASE5 T3), from Apple's public pages for `beginSheet`, `endSheet`,
// `attachedSheet`, `sheetParent` and `isSheet`. A sheet is a window that
// hangs from the title bar of another, which it blocks until the sheet ends;
// its completion handler hears the response.
//
// Where the window system keeps a sheet attached (`otorongo_window_v1`, the
// WindowServer: the sheet is held under the parent's title bar, in front, and
// moves with it) the backend says so; where it doesn't, AppKit places the
// sheet by hints and follows the parent's moves as well as a client can, and
// the sheet is an ordinary window to the system (ADR-0004: an optional
// enhancement).
//
// A sheet is drawn with no title bar (a titled window loses it while it is a
// sheet), on the pinstripe, with a grey rim at the sides and below.
// **Unverified:** the whole look (the gallery has no sheet:
// REFERENCE-SCREENS §5), the rim's grey, and the slide: the sheet appears
// and goes at once. **Not here:** a sheet on a sheet runs in order (a second
// waits for the first, as Apple's page says), but a modal loop under a
// sheet isn't tested; and the parent is blocked by dropping its pointer and
// key input, as the modal loop does.

import CoreFoundation
@_spi(Otorongo) internal import Appearance

extension NSWindow {
    /// The sheets hanging from this window, the one showing first.
    public var sheets: [NSWindow] { attachedSheet.map { [$0] } ?? [] }

    /// Show `sheet` hanging from this window. It waits its turn when another
    /// hangs there; `handler` hears the response when it ends.
    public func beginSheet(_ sheet: NSWindow, completionHandler handler: ((NSApplication.ModalResponse) -> Void)? = nil) {
        guard sheet !== self, !sheet.isSheet else { return }
        guard attachedSheet == nil else {
            _waitingSheets.append((sheet, handler))
            return
        }
        // The size of what it holds is what it keeps.
        let content = sheet.contentRect(forFrameRect: sheet.frame).size
        sheet._sheetCompletion = handler
        sheet.sheetParent = self
        attachedSheet = sheet
        var f = sheet.frame
        f.size = sheet.frameRect(forContentRect: NSRect(origin: .zero, size: content)).size
        sheet.setFrame(f, display: false)
        if let b = sheet._backend, let p = _backend { _ = b.attachAsSheet(to: p) }
        _positionSheet(sheet)
        // The sheet takes the keys; the parent keeps being the main window.
        sheet.makeKeyAndOrderFront(nil)
        NotificationCenter.default.post(name: NSWindow.willBeginSheetNotification, object: self)
    }

    public func endSheet(_ sheet: NSWindow) { endSheet(sheet, returnCode: .cancel) }

    /// End `sheet`: it goes, and its handler hears `returnCode`.
    public func endSheet(_ sheet: NSWindow, returnCode: NSApplication.ModalResponse) {
        guard attachedSheet === sheet else {
            // One still waiting is dropped.
            if let i = _waitingSheets.firstIndex(where: { $0.0 === sheet }) {
                let (_, handler) = _waitingSheets.remove(at: i)
                handler?(returnCode)
            }
            return
        }
        let content = sheet.contentRect(forFrameRect: sheet.frame).size
        let handler = sheet._sheetCompletion
        sheet._sheetCompletion = nil
        sheet._backend?.detachSheet()
        sheet.orderOut(nil)
        attachedSheet = nil
        sheet.sheetParent = nil
        // Back to what it was: the title bar returns with its room.
        var f = sheet.frame
        f.size = sheet.frameRect(forContentRect: NSRect(origin: .zero, size: content)).size
        sheet.setFrame(f, display: false)
        NotificationCenter.default.post(name: NSWindow.didEndSheetNotification, object: self)
        if isVisible { makeKey() }
        handler?(returnCode)
        // The next waits no longer.
        if !_waitingSheets.isEmpty {
            let (next, h) = _waitingSheets.removeFirst()
            beginSheet(next, completionHandler: h)
        }
    }

    public static let willBeginSheetNotification = Notification.Name("NSWindowWillBeginSheetNotification")
    public static let didEndSheetNotification = Notification.Name("NSWindowDidEndSheetNotification")

    /// Hang `sheet` from this window's title bar, centred on it.
    /// How far below the window's top a sheet hangs: what is above the content.
    var _sheetOffset: CGFloat { _hasTitleBar ? _titleBarHeight + _toolbarHeight + _menuStripHeight : 0 }

    func _positionSheet(_ sheet: NSWindow) {
        let bar = _sheetOffset
        let x = frame.midX - sheet.frame.width / 2
        let y = frame.maxY - bar - sheet.frame.height
        sheet.setFrameOrigin(NSPoint(x: x.rounded(), y: y.rounded()))
    }

    func _drawSheetBackground(size: NSSize, in c: CGContext) {
        try? Appearance.drawPart("pinstripe", in: CGRect(origin: .zero, size: size), context: c)
        // Rims at the sides and below; the top is the parent's.
        c.setFillColor(CGColor(gray: 0.55, alpha: 1))
        c.fill(CGRect(x: 0, y: 0, width: 1, height: size.height))
        c.fill(CGRect(x: size.width - 1, y: 0, width: 1, height: size.height))
        c.fill(CGRect(x: 0, y: 0, width: size.width, height: 1))
    }
}
