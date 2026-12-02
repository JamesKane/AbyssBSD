// SPDX-License-Identifier: BSD-2-Clause
//
// NSFont (PHASE3 P3.5): the fonts controls draw with, on OtoText's font
// chains. Jaguar's system font is Lucida Grande; Otorongo's is the theme's
// `interface` family (Noto Sans, docs/decisions/system-font.md), with the
// theme's fallbacks for missing glyphs. Sizes are Jaguar's: 13 pt for
// controls, 11 for small controls, 10 for labels.
//
// `TextLine` is AppKit's own: one shaped line placed and drawn in a view,
// flipped or not.

@_spi(Otorongo) internal import Appearance
@_spi(Otorongo) internal import OtoText

#if OTO_OBJC
@objc(NSFont) @objcMembers
#endif
/// `@unchecked Sendable`: its stored properties are all `let`, so a font is
/// immutable once made. `open` as Cocoa's is; a subclass adding mutable state
/// must guard it itself (the conformance is inherited).
open class NSFont: NSObject, @unchecked Sendable {
    public let pointSize: CGFloat
    public let fontName: String
    let role: TextRole
    let bold: Bool

    init(role: TextRole, bold: Bool, size: CGFloat, name: String) {
        self.role = role; self.bold = bold; self.pointSize = size; self.fontName = name
        super.init()
    }

    /// A font by PostScript-style name. Jaguar's Lucida Grande and Helvetica
    /// map to the theme's interface family, Monaco and Courier to its fixed
    /// pitch family; a name ending in "Bold" is bold.
    public convenience init?(name fontName: String, size fontSize: CGFloat) {
        let lower = fontName.lowercased()
        let mono = lower.contains("monaco") || lower.contains("courier") || lower.contains("mono")
        let bold = lower.hasSuffix("bold") || lower.contains("-bold")
        self.init(role: mono ? .mono : .interface, bold: bold, size: fontSize > 0 ? fontSize : 12, name: fontName)
    }

    public class var systemFontSize: CGFloat { 13 }
    public class var smallSystemFontSize: CGFloat { 11 }
    public class var labelFontSize: CGFloat { 10 }

    public class func systemFont(ofSize fontSize: CGFloat) -> NSFont {
        NSFont(role: .interface, bold: false, size: fontSize > 0 ? fontSize : systemFontSize, name: "LucidaGrande")
    }
    public class func boldSystemFont(ofSize fontSize: CGFloat) -> NSFont {
        NSFont(role: .interface, bold: true, size: fontSize > 0 ? fontSize : systemFontSize, name: "LucidaGrande-Bold")
    }
    public class func labelFont(ofSize fontSize: CGFloat) -> NSFont {
        NSFont(role: .interface, bold: false, size: fontSize > 0 ? fontSize : labelFontSize, name: "LucidaGrande")
    }
    public class func controlContentFont(ofSize fontSize: CGFloat) -> NSFont { systemFont(ofSize: fontSize) }
    public class func messageFont(ofSize fontSize: CGFloat) -> NSFont { systemFont(ofSize: fontSize) }
    public class func userFont(ofSize fontSize: CGFloat) -> NSFont? { systemFont(ofSize: fontSize > 0 ? fontSize : 12) }
    public class func userFixedPitchFont(ofSize fontSize: CGFloat) -> NSFont? {
        NSFont(role: .mono, bold: false, size: fontSize > 0 ? fontSize : 10, name: "Monaco")
    }

    var chain: [Font] { Appearance.fonts(role, bold: bold) }

    private var metrics: Font.Metrics? { chain.first?.metrics(size: pointSize) }
    public var ascender: CGFloat { metrics?.ascent ?? pointSize * 0.8 }
    /// Negative, as Cocoa reports it.
    public var descender: CGFloat { -(metrics?.descent ?? pointSize * 0.2) }
    public var capHeight: CGFloat { metrics?.capHeight ?? pointSize * 0.7 }
    public var xHeight: CGFloat { metrics?.xHeight ?? pointSize * 0.5 }
    public var leading: CGFloat { metrics?.leading ?? 0 }

    open override func isEqual(_ object: Any?) -> Bool {
        guard let o = object as? NSFont else { return false }
        return o.role == role && o.bold == bold && o.pointSize == pointSize
    }
    open override var hash: Int { Int(pointSize * 10) ^ (bold ? 1 : 0) ^ role.hashValue }
}

/// One line of text, shaped once, for a control to place and draw.
struct TextLine {
    let text: String
    let font: NSFont
    let run: ShapedRun

    init(_ text: String, font: NSFont) {
        self.text = text; self.font = font
        run = Shaper.shape(text, size: font.pointSize, fonts: font.chain)
    }

    var width: CGFloat { run.width }

    /// The x offset of each character boundary, from 0 to `width`: one entry
    /// per Character plus the end.
    var characterOffsets: [CGFloat] {
        var out: [CGFloat] = [0]
        var prefix = ""
        for ch in text {
            prefix.append(ch)
            out.append(Shaper.shape(prefix, size: font.pointSize, fonts: font.chain).width)
        }
        return out
    }

    /// Draw with the baseline starting at `origin`, in the view's
    /// coordinates (`flipped`: y grows down).
    func draw(at origin: CGPoint, flipped: Bool, color: CGColor, in c: CGContext) {
        c.saveGState()
        c.translateBy(x: origin.x, y: origin.y)
        if flipped { c.scaleBy(x: 1, y: -1) }
        c.setFillColor(color)
        c.draw(run, at: .zero)
        c.restoreGState()
    }
}

/// Draw Appearance part `name` in `rect` of a view's coordinates. Parts
/// draw in y-up user space; in a flipped view the CTM is flipped around
/// `rect` so the part comes out upright.
@MainActor
func drawPart(_ name: String, state: PartState = PartState(), in rect: NSRect, flipped: Bool, context c: CGContext) {
    if flipped {
        c.saveGState()
        c.translateBy(x: 0, y: rect.minY + rect.maxY)
        c.scaleBy(x: 1, y: -1)
        try? Appearance.drawPart(name, state: state, in: rect, context: c)
        c.restoreGState()
    } else {
        try? Appearance.drawPart(name, state: state, in: rect, context: c)
    }
}

// MARK: - Catalogue colours

extension NSColor {
    /// A colour from the theme's tokens, or `fallback`.
    static func themed(_ token: String, _ fallback: NSColor) -> NSColor {
        Appearance.theme.color(token).map { NSColor(cgColor: $0) } ?? fallback
    }

    public static var controlColor: NSColor { .white }
    public static var controlBackgroundColor: NSColor { .white }
    public static var textBackgroundColor: NSColor { .white }
    public static var windowBackgroundColor: NSColor { NSColor(calibratedWhite: 0.93, alpha: 1) }
    public static var disabledControlTextColor: NSColor { themed("ctl.buttonTextDisabled", NSColor(calibratedWhite: 0.6, alpha: 1)) }
    public static var selectedTextBackgroundColor: NSColor { themed("ctl.selection", NSColor(calibratedRed: 0.71, green: 0.84, blue: 1, alpha: 1)) }
    public static var selectedTextColor: NSColor { .black }
    public static var keyboardFocusIndicatorColor: NSColor { themed("ctl.focus", NSColor(calibratedRed: 0.27, green: 0.48, blue: 0.82, alpha: 1)) }
    public static var gridColor: NSColor { NSColor(calibratedWhite: 0.8, alpha: 1) }
    public static var lightGray: NSColor { NSColor(calibratedWhite: 2.0 / 3.0, alpha: 1) }
    public static var darkGray: NSColor { NSColor(calibratedWhite: 1.0 / 3.0, alpha: 1) }
}
