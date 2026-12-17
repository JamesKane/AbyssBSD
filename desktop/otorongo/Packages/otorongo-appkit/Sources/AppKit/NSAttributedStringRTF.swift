// SPDX-License-Identifier: BSD-2-Clause
//
// RTF for attributed strings (PHASE5 T4): `init?(rtf:)` and `rtf(from:)`,
// between `NSAttributedString` and OtoRTF's neutral model, which does the
// bytes. Spellings follow Apple's public documentation, less the
// `documentAttributes` parameters (an unsafe pointer, and a key type
// Foundation lacks here): the reader
// takes none, and neither does the writer.
//
// What goes through: font family, size, bold and italic; underline and
// strike-through; foreground and background colours; baseline offset;
// alignment, base writing direction (`\rtlpar`, `\ltrpar`; natural writes neither), the
// character direction as `\rtlch`/`\ltrch` (an override is written as its embedding), indents, paragraph spacing, line height and tab stops. A font
// name is kept as written, so Helvetica stays Helvetica in the file even
// though the theme draws it in its own interface face.

@_spi(Otorongo) internal import OtoRTF
public import Foundation

private let defaultFontName = "Helvetica"

extension NSTextStorage {
    /// Reads RTF; nil if the bytes are not RTF. A method of the text storage
    /// and not of `NSAttributedString` as on a Mac: the stock class cannot
    /// hold AppKit's attribute values reliably on this Foundation (PHASE5 §3,
    /// P5.0a), the storage can.
    public convenience init?(rtf data: Data) {
        guard let doc = try? RTFReader.read([UInt8](data)) else { return nil }
        self.init(string: doc.string)
        for r in doc.runs {
            setAttributes(NSAttributedString.attributes(of: r.style), range: NSRange(location: r.range.lowerBound, length: r.range.count))
        }
        for p in doc.paragraphs {
            addAttribute(.paragraphStyle, value: NSAttributedString.paragraphStyle(of: p.style),
                         range: NSRange(location: p.range.lowerBound, length: p.range.count))
        }
    }
}

extension NSAttributedString {
    /// The RTF for a range, nil if the range is outside the string.
    public func rtf(from range: NSRange) -> Data? {
        guard range.location >= 0, range.length >= 0, NSMaxRange(range) <= length else { return nil }
        let sub = attributedSubstring(from: range)
        var doc = RTFDocument()
        doc.text = Array(sub.string.utf16)
        var at = 0
        let whole = NSRange(location: 0, length: sub.length)
        while at < sub.length {
            var eff = NSRange(location: 0, length: 0)
            let a = unsafe sub.attributes(at: at, effectiveRange: &eff)
            let r = NSIntersectionRange(eff, whole)
            let upper = max(r.location + r.length, at + 1)
            doc.runs.append(RTFRun(range: at..<upper, style: Self.characterStyle(of: a)))
            at = upper
        }
        // Paragraphs: split at newlines; each takes the style at its first character.
        var start = 0
        let text = doc.text
        while start < text.count {
            var end = start
            while end < text.count, text[end] != 0x0A { end += 1 }
            let stop = min(end + 1, text.count)
            let ps = unsafe sub.attribute(.paragraphStyle, at: start, effectiveRange: nil) as? NSParagraphStyle
            doc.paragraphs.append(RTFParagraph(range: start..<stop, style: ps.map(Self.paragraphStyle(of:)) ?? RTFParagraphStyle()))
            start = stop
        }
        return Data(RTFWriter.write(doc))
    }

    // MARK: Model to attributes

    static func attributes(of s: RTFCharacterStyle) -> [NSAttributedString.Key: Any] {
        var name = s.fontName
        if s.bold { name += "-Bold" }
        if s.italic { name += s.bold ? "Italic" : "-Italic" }
        var a: [NSAttributedString.Key: Any] = [:]
        a[.font] = NSFont(name: name, size: CGFloat(s.fontSize)) ?? NSFont.userFont(ofSize: CGFloat(s.fontSize))
        if s.underline { a[.underlineStyle] = NSUnderlineStyle.single.rawValue }
        if s.strikethrough { a[.strikethroughStyle] = NSUnderlineStyle.single.rawValue }
        if let c = s.foreground { a[.foregroundColor] = color(c) }
        if let c = s.background { a[.backgroundColor] = color(c) }
        if s.baselineOffset != 0 { a[.baselineOffset] = s.baselineOffset }
        switch s.direction {
        case .natural: break
        case .leftToRight: a[.writingDirection] = 0
        case .rightToLeft: a[.writingDirection] = 1
        }
        return a
    }

    static func color(_ c: RTFColor) -> NSColor {
        NSColor(calibratedRed: CGFloat(c.red) / 255, green: CGFloat(c.green) / 255, blue: CGFloat(c.blue) / 255, alpha: 1)
    }

    static func paragraphStyle(of p: RTFParagraphStyle) -> NSParagraphStyle {
        let s = NSMutableParagraphStyle()
        switch p.alignment {
        case .natural: s.alignment = .natural
        case .left: s.alignment = .left
        case .right: s.alignment = .right
        case .center: s.alignment = .center
        case .justified: s.alignment = .justified
        }
        switch p.direction {
        case .natural: s.baseWritingDirection = .natural
        case .leftToRight: s.baseWritingDirection = .leftToRight
        case .rightToLeft: s.baseWritingDirection = .rightToLeft
        }
        s.headIndent = CGFloat(p.leftIndent)
        s.firstLineHeadIndent = CGFloat(p.leftIndent + p.firstLineIndent)
        s.tailIndent = p.rightIndent == 0 ? 0 : -CGFloat(p.rightIndent)
        s.paragraphSpacingBefore = CGFloat(p.spaceBefore)
        s.paragraphSpacing = CGFloat(p.spaceAfter)
        s.lineHeightMultiple = CGFloat(p.lineHeightMultiple)
        s.minimumLineHeight = CGFloat(p.minimumLineHeight)
        s.maximumLineHeight = CGFloat(p.maximumLineHeight)
        s.tabStops = p.tabs.map {
            NSTextTab(type: $0.kind == .right ? .rightTabStopType : $0.kind == .center ? .centerTabStopType
                      : $0.kind == .decimal ? .decimalTabStopType : .leftTabStopType, location: CGFloat($0.position))
        }
        return s
    }

    // MARK: Attributes to model

    static func characterStyle(of a: [NSAttributedString.Key: Any]) -> RTFCharacterStyle {
        var s = RTFCharacterStyle()
        if let f = a[.font] as? NSFont {
            s.fontName = baseName(f.fontName)
            s.fontSize = Double(f.pointSize)
            s.bold = f.isBold
            s.italic = f.isItalic
        } else {
            s.fontName = defaultFontName
        }
        func on(_ k: NSAttributedString.Key) -> Bool {
            ((a[k] as? Int) ?? (a[k] as? NSNumber)?.intValue ?? 0) != 0
        }
        s.underline = on(.underlineStyle)
        s.strikethrough = on(.strikethroughStyle)
        s.foreground = (a[.foregroundColor] as? NSColor).map(rtfColor)
        s.background = (a[.backgroundColor] as? NSColor).map(rtfColor)
        s.baselineOffset = (a[.baselineOffset] as? Double) ?? (a[.baselineOffset] as? CGFloat).map(Double.init) ?? 0
        // RTF has `\ltrch` and `\rtlch` and no override: an override (2, 3) is written as its embedding.
        if let raw = a[.writingDirection] {
            let v = (raw as? Int) ?? (raw as? Double).map(Int.init) ?? (raw as? NSNumber)?.intValue ?? -1
            if v == 0 || v == 2 { s.direction = .leftToRight } else if v == 1 || v == 3 { s.direction = .rightToLeft }
        }
        return s
    }

    /// "Helvetica-BoldOblique" is Helvetica; the style words are the flags'.
    static func baseName(_ n: String) -> String {
        guard let dash = n.firstIndex(of: "-") else { return n }
        return String(n[..<dash])
    }

    static func rtfColor(_ c: NSColor) -> RTFColor {
        let v = c._rgba
        func b(_ x: CGFloat) -> UInt8 { UInt8(max(0, min(255, (x * 255).rounded()))) }
        return RTFColor(red: b(v.r), green: b(v.g), blue: b(v.b))
    }

    static func paragraphStyle(of s: NSParagraphStyle) -> RTFParagraphStyle {
        var p = RTFParagraphStyle()
        switch s.alignment {
        case .right: p.alignment = .right
        case .center: p.alignment = .center
        case .justified: p.alignment = .justified
        case .left: p.alignment = .left
        default: p.alignment = .natural
        }
        switch s.baseWritingDirection {
        case .leftToRight: p.direction = .leftToRight
        case .rightToLeft: p.direction = .rightToLeft
        default: p.direction = .natural
        }
        p.leftIndent = Double(s.headIndent)
        p.firstLineIndent = Double(s.firstLineHeadIndent - s.headIndent)
        p.rightIndent = s.tailIndent < 0 ? Double(-s.tailIndent) : 0
        p.spaceBefore = Double(s.paragraphSpacingBefore)
        p.spaceAfter = Double(s.paragraphSpacing)
        p.lineHeightMultiple = Double(s.lineHeightMultiple)
        p.minimumLineHeight = Double(s.minimumLineHeight)
        p.maximumLineHeight = Double(s.maximumLineHeight)
        p.tabs = s.tabStops.map { RTFTab(position: Double($0.location), kind: $0.tabStopType == .rightTabStopType ? .right
                                         : $0.tabStopType == .centerTabStopType ? .center : $0.tabStopType == .decimalTabStopType ? .decimal : .left) }
        return p
    }
}
