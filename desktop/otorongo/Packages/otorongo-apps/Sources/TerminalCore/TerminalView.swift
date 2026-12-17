// SPDX-License-Identifier: BSD-2-Clause
//
// The grid a terminal draws: one character to a cell, the cursor a block, the
// scrollback above the screen in the scroll view's document (PHASE5 T5).
//
// Geometry is Jaguar's, measured from the `commandprompt` reference: cells
// 6 by 14 points for a 10-point Monaco, the first row 3 points under the top
// and the text 5 points in from the left. The view is as tall as its
// history, and the scroll view shows the bottom of it while output arrives;
// scrolled up, it stays where it is.
//
// Each cell is drawn at its own position, never as a run, so that a font whose
// advance is not a whole number of points (the theme's Monaco stand-in is
// 6.02) cannot drift across 80 columns.

@_spi(Otorongo) import AppKit
import Foundation
import TerminalEngine

@MainActor
@Responder
public final class TerminalView: NSView, NSMenuItemValidation, NSServicesMenuRequestor {
    public static let leftMargin: CGFloat = 5, rightMargin: CGFloat = 3, verticalMargin: CGFloat = 3

    public let session: TerminalSession
    public let font: NSFont
    private let boldFont: NSFont
    public let cellWidth: CGFloat
    public let cellHeight: CGFloat
    private let baseline: CGFloat

    /// What is selected, as places in the text (scrollback first).
    private var anchor: TextPoint?
    private var head: TextPoint?
    /// Whether the window is the one in front: a block cursor when it is, an outline when not.
    private var isActive: Bool { window?.isKeyWindow == true && window?.firstResponder === self }

    public init(session: TerminalSession, fontSize: CGFloat = 10) {
        self.session = session
        font = NSFont.userFixedPitchFont(ofSize: fontSize) ?? NSFont.systemFont(ofSize: fontSize)
        boldFont = NSFont(name: "Monaco-Bold", size: fontSize) ?? font
        cellWidth = max(1, font.advance(of: "M").rounded())
        cellHeight = (font.lineHeight).rounded(.up) + 2
        baseline = font.ascender.rounded() + 1
        super.init(frame: NSRect(x: 0, y: 0, width: Self.leftMargin + CGFloat(session.screen.cols) * cellWidth + Self.rightMargin,
                                 height: 2 * Self.verticalMargin + CGFloat(session.screen.rows) * cellHeight))
        session.onChange = { [weak self] in self?.screenChanged() }
    }
    public required init?(coder: NSCoder) { fatalError("not coded") }

    public override var isFlipped: Bool { true }
    public override var acceptsFirstResponder: Bool { true }

    /// The size of a window's content that shows `columns` by `rows` cells.
    public func contentSize(columns: Int, rows: Int) -> NSSize {
        NSSize(width: Self.leftMargin + CGFloat(columns) * cellWidth + Self.rightMargin,
               height: 2 * Self.verticalMargin + CGFloat(rows) * cellHeight)
    }

    // MARK: Lines

    /// The lines on show: history and the screen, or the alternate screen alone.
    private var history: Int { session.screen.usingAlternate ? 0 : session.screen.scrollback.count }
    private var lineCount: Int { history + session.screen.rows }
    private func line(_ i: Int) -> [Cell] {
        let s = session.screen
        return i < history ? s.scrollback[i] : s.grid[i - history]
    }

    private func screenChanged() {
        fit()
        needsDisplay = true
    }

    /// Size the view to its history, and the screen to the room there is: the
    /// number of cells that fit in the scroll view's clip.
    public func fit() {
        guard let scroll = enclosingScrollView else { return }
        let visible = scroll.contentSize
        let cols = max(1, Int(((visible.width - Self.leftMargin - Self.rightMargin) / cellWidth).rounded(.down)))
        let rows = max(1, Int(((visible.height - 2 * Self.verticalMargin) / cellHeight).rounded(.down)))
        let atBottom = isAtBottom
        if cols != session.screen.cols || rows != session.screen.rows { session.resize(rows: rows, columns: cols) }
        let height = max(visible.height, 2 * Self.verticalMargin + CGFloat(lineCount) * cellHeight)
        if abs(frame.height - height) > 0.5 || abs(frame.width - visible.width) > 0.5 {
            setFrameSize(NSSize(width: visible.width, height: height))
        }
        if atBottom { scrollToBottom() }
    }

    private var isAtBottom: Bool {
        guard let clip = enclosingScrollView?.contentView else { return true }
        return clip.bounds.maxY >= frame.height - cellHeight / 2
    }

    public func scrollToBottom() {
        guard let scroll = enclosingScrollView else { return }
        let y = max(0, frame.height - scroll.contentSize.height)
        scroll.contentView.scroll(to: NSPoint(x: 0, y: y))
        scroll.reflectScrolledClipView(scroll.contentView)
    }

    // MARK: Drawing

    static let ansi: [(UInt8, UInt8, UInt8)] = [
        (0, 0, 0), (205, 0, 0), (0, 205, 0), (205, 205, 0), (0, 0, 238), (205, 0, 205), (0, 205, 205), (229, 229, 229),
        (127, 127, 127), (255, 0, 0), (0, 255, 0), (255, 255, 0), (92, 92, 255), (255, 0, 255), (0, 255, 255), (255, 255, 255),
    ]

    /// xterm's palette: the 16 above, a 6×6×6 cube and 24 greys.
    static func rgb(_ c: TermColor) -> (UInt8, UInt8, UInt8)? {
        switch c {
        case .default: return nil
        case .rgb(let r, let g, let b): return (r, g, b)
        case .indexed(let n):
            if n < 16 { return ansi[Int(n)] }
            if n < 232 {
                let i = Int(n) - 16, level: (Int) -> UInt8 = { $0 == 0 ? 0 : UInt8(55 + 40 * $0) }
                return (level(i / 36), level(i / 6 % 6), level(i % 6))
            }
            let v = UInt8(8 + 10 * (Int(n) - 232))
            return (v, v, v)
        }
    }

    static func color(_ c: (UInt8, UInt8, UInt8)) -> NSColor {
        NSColor(calibratedRed: CGFloat(c.0) / 255, green: CGFloat(c.1) / 255, blue: CGFloat(c.2) / 255, alpha: 1)
    }

    /// The pen colours a cell is drawn in: nil is the default (black on white).
    private func colors(_ a: CellAttributes) -> (fg: (UInt8, UInt8, UInt8), bg: (UInt8, UInt8, UInt8)?) {
        var fg = Self.rgb(a.fg) ?? (0, 0, 0)
        var bg = Self.rgb(a.bg)
        if a.inverse { let was = fg; fg = bg ?? (255, 255, 255); bg = was }
        if a.dim { fg = (UInt8((Int(fg.0) + 255) / 2), UInt8((Int(fg.1) + 255) / 2), UInt8((Int(fg.2) + 255) / 2)) }
        return (fg, bg)
    }

    private func origin(row: Int, col: Int) -> NSPoint {
        NSPoint(x: Self.leftMargin + CGFloat(col) * cellWidth, y: Self.verticalMargin + CGFloat(row) * cellHeight)
    }

    public override func draw(_ dirtyRect: NSRect) {
        guard let c = NSGraphicsContext.current?.cgContext else { return }
        c.setFillColor(NSColor.white.cgColor)
        c.fill(dirtyRect)
        let first = max(0, Int(((dirtyRect.minY - Self.verticalMargin) / cellHeight).rounded(.down)))
        let last = min(lineCount - 1, Int(((dirtyRect.maxY - Self.verticalMargin) / cellHeight).rounded(.down)))
        guard first <= last else { return }
        let selected = selectionRange
        for row in first...last {
            let cells = line(row)
            for (col, cell) in cells.enumerated() {
                let p = origin(row: row, col: col)
                let inSelection = selected.map { TextPoint(line: row, col: col) >= $0.0 && TextPoint(line: row, col: col) <= $0.1 } ?? false
                let (fg, bg) = colors(cell.attrs)
                if inSelection {
                    c.setFillColor(NSColor.selectedTextBackgroundColor.cgColor)
                    c.fill(NSRect(x: p.x, y: p.y, width: cellWidth, height: cellHeight))
                } else if let bg {
                    c.setFillColor(Self.color(bg).cgColor)
                    c.fill(NSRect(x: p.x, y: p.y, width: cellWidth, height: cellHeight))
                }
                drawGlyph(cell, fg: inSelection ? (0, 0, 0) : fg, at: p, in: c)
            }
        }
        drawCursor(in: c)
    }

    private func drawGlyph(_ cell: Cell, fg: (UInt8, UInt8, UInt8), at p: NSPoint, in c: CGContext) {
        let s = cell.scalar
        if s != " " && !cell.attrs.invisible {
            (cell.attrs.bold ? boldFont : font).draw(String(Character(s)), baseline: NSPoint(x: p.x, y: p.y + baseline),
                                                      color: Self.color(fg), flipped: true, in: c)
        }
        if cell.attrs.underline || cell.attrs.strike {
            c.setFillColor(Self.color(fg).cgColor)
            if cell.attrs.underline { c.fill(NSRect(x: p.x, y: p.y + baseline + 1, width: cellWidth, height: 1)) }
            if cell.attrs.strike { c.fill(NSRect(x: p.x, y: p.y + baseline - font.xHeight / 2, width: cellWidth, height: 1)) }
        }
    }

    private func drawCursor(in c: CGContext) {
        let s = session.screen
        guard s.cursorVisible else { return }
        let row = history + s.cursorRow
        let p = origin(row: row, col: s.cursorCol)
        let cell = NSRect(x: p.x, y: p.y, width: cellWidth, height: cellHeight)
        // Jaguar's block is a flat 0x55 grey; a window not in front shows it hollow.
        let grey = NSColor(calibratedWhite: 0x55 / 255.0, alpha: 1)
        if isActive {
            c.setFillColor(grey.cgColor)
            c.fill(cell)
            let under = s.cell(s.cursorRow, s.cursorCol)
            if under.scalar != " " {
                font.draw(String(Character(under.scalar)), baseline: NSPoint(x: p.x, y: p.y + baseline),
                          color: .white, flipped: true, in: c)
            }
        } else {
            c.setStrokeColor(grey.cgColor)
            c.stroke(cell.insetBy(dx: 0.5, dy: 0.5))
        }
    }

    // MARK: Keys

    public override func keyDown(with event: NSEvent) {
        let flags = event.modifierFlags
        if flags.contains(.command) { super.keyDown(with: event); return }
        var mods: KeyEncoder.Modifiers = []
        if flags.contains(.shift) { mods.insert(.shift) }
        if flags.contains(.option) { mods.insert(.option) }
        if flags.contains(.control) { mods.insert(.control) }
        let bytes = KeyEncoder.encode(characters: event.characters ?? "", unmodified: event.charactersIgnoringModifiers,
                                      mods: mods, appCursor: session.screen.applicationCursorKeys)
        guard !bytes.isEmpty else { return }
        clearSelection()
        if !isAtBottom { scrollToBottom() }
        session.send(bytes)
    }

    public override func becomeFirstResponder() -> Bool { needsDisplay = true; return true }
    public override func resignFirstResponder() -> Bool { needsDisplay = true; return true }

    // MARK: The mouse and the selection

    private func point(for event: NSEvent) -> TextPoint {
        let p = convert(event.locationInWindow, from: nil)
        let line = min(max(0, Int(((p.y - Self.verticalMargin) / cellHeight).rounded(.down))), lineCount - 1)
        let col = min(max(0, Int(((p.x - Self.leftMargin) / cellWidth).rounded(.down))), session.screen.cols - 1)
        return TextPoint(line: line, col: col)
    }

    /// Selection in the engine's coordinates, which count the history the main
    /// screen has; on the alternate screen there is none and the two agree.
    private var selectionRange: (TextPoint, TextPoint)? {
        guard let a = anchor, let h = head, a != h || selectedWord else { return nil }
        return a <= h ? (a, h) : (h, a)
    }
    private var selectedWord = false

    public override func mouseDown(with event: NSEvent) {
        window?.makeFirstResponder(self)
        let p = point(for: event)
        switch event.clickCount {
        case 2: let (a, b) = word(at: p); anchor = a; head = b; selectedWord = true
        case 3...: anchor = TextPoint(line: p.line, col: 0); head = TextPoint(line: p.line, col: session.screen.cols - 1); selectedWord = true
        default: anchor = p; head = p; selectedWord = false
        }
        needsDisplay = true
    }

    public override func mouseDragged(with event: NSEvent) {
        guard anchor != nil else { return }
        head = point(for: event)
        needsDisplay = true
    }

    private func word(at p: TextPoint) -> (TextPoint, TextPoint) {
        let cells = line(p.line)
        func inWord(_ s: Unicode.Scalar) -> Bool {
            s.properties.isAlphabetic || ("0"..."9").contains(s) || "-_./~:@%+=?&#".unicodeScalars.contains(s)
        }
        guard p.col < cells.count, inWord(cells[p.col].scalar) else { return (p, p) }
        var a = p.col, b = p.col
        while a > 0 && inWord(cells[a - 1].scalar) { a -= 1 }
        while b < cells.count - 1 && inWord(cells[b + 1].scalar) { b += 1 }
        return (TextPoint(line: p.line, col: a), TextPoint(line: p.line, col: b))
    }

    private func clearSelection() {
        guard anchor != nil else { return }
        anchor = nil; head = nil; selectedWord = false
        needsDisplay = true
    }

    /// The selected text, as it would be copied.
    public var selectedText: String? {
        guard let (a, b) = selectionRange else { return nil }
        var out = ""
        for i in a.line...min(b.line, lineCount - 1) {
            let cells = line(i)
            let from = i == a.line ? min(a.col, cells.count - 1) : 0
            let to = i == b.line ? min(b.col, cells.count - 1) : cells.count - 1
            guard from <= to else { out += i < b.line ? "\n" : ""; continue }
            var piece = String(String.UnicodeScalarView(cells[from...to].map(\.scalar)))
            let wraps = cells.last?.wrapsToNext == true && to == cells.count - 1
            if !wraps { while piece.last == " " { piece.removeLast() } }
            out += piece
            if i < b.line && !wraps { out += "\n" }
        }
        return out
    }

    // MARK: Services

    /// This view for the selection it can give as text, and for text it can
    /// take as typed (a running shell).
    public override func validRequestor(forSendType sendType: NSPasteboard.PasteboardType?,
                                        returnType: NSPasteboard.PasteboardType?) -> Any? {
        let sends = sendType == nil || (sendType == .string && selectedText?.isEmpty == false)
        let returns = returnType == nil || (returnType == .string && session.isRunning)
        return sends && returns ? self : super.validRequestor(forSendType: sendType, returnType: returnType)
    }

    public func writeSelection(to pboard: NSPasteboard, types: [NSPasteboard.PasteboardType]) -> Bool {
        guard types.contains(.string), let text = selectedText, !text.isEmpty else { return false }
        return pboard.setString(text, forType: .string)
    }

    public func readSelection(from pboard: NSPasteboard) -> Bool {
        guard session.isRunning, let text = pboard.string(forType: .string), !text.isEmpty else { return false }
        session.send(Paste.bytes(text, bracketed: session.screen.bracketedPaste))
        return true
    }

    // MARK: Actions

    @IBAction public func copy(_ sender: Any?) {
        guard let text = selectedText, !text.isEmpty else { return }
        NSPasteboard.general.clearContents()
        _ = NSPasteboard.general.setString(text, forType: .string)
    }

    @IBAction public func paste(_ sender: Any?) {
        guard let text = NSPasteboard.general.string(forType: .string), !text.isEmpty else { return }
        session.send(Paste.bytes(text, bracketed: session.screen.bracketedPaste))
        if !isAtBottom { scrollToBottom() }
    }

    @IBAction public func selectAll(_ sender: Any?) {
        anchor = TextPoint(line: 0, col: 0)
        head = TextPoint(line: lineCount - 1, col: session.screen.cols - 1)
        selectedWord = true
        needsDisplay = true
    }

    @IBAction public func clearScrollback(_ sender: Any?) {
        clearSelection()
        session.clearScrollback()
    }

    public func validateMenuItem(_ menuItem: NSMenuItem) -> Bool {
        switch menuItem.action {
        case Selector("copy:")?: return selectedText?.isEmpty == false
        case Selector("paste:")?: return session.isRunning && NSPasteboard.general.string(forType: .string) != nil
        case Selector("clearScrollback:")?: return !session.screen.scrollback.isEmpty
        default: return true
        }
    }
}
