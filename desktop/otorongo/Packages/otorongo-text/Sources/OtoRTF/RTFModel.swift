// SPDX-License-Identifier: BSD-2-Clause
//
// The neutral document model RTF is read into and written from (PHASE5 T4).
// It knows nothing of AppKit: AppKit's adapter turns it into an attributed
// string and back. Lengths are in points (RTF's twips are divided by 20, its
// half-points by 2); text is UTF-16, as `NSString` indexes it.

public struct RTFColor: Equatable, Sendable {
    public var red: UInt8, green: UInt8, blue: UInt8
    public init(red: UInt8, green: UInt8, blue: UInt8) { self.red = red; self.green = green; self.blue = blue }
}

/// `natural` is "no alignment word": the leading edge of the paragraph (left, or right in a right-to-left one).
/// `left` and `right` are the physical edges, from `\ql` and `\qr`.
@frozen public enum RTFAlignment: Equatable, Sendable { case natural, left, right, center, justified }

/// A writing direction. For a paragraph: `\ltrpar` and `\rtlpar`; `natural` is no word at all (the first strong
/// character decides). For characters: `\ltrch` and `\rtlch`; `natural` is none set.
@frozen public enum RTFDirection: Equatable, Sendable { case natural, leftToRight, rightToLeft }

public struct RTFTab: Equatable, Sendable {
    public enum Kind: Equatable, Sendable { case left, right, center, decimal }
    public var position: Double
    public var kind: Kind
    public init(position: Double, kind: Kind = .left) { self.position = position; self.kind = kind }
}

public struct RTFCharacterStyle: Equatable, Sendable {
    public var fontName: String = "Helvetica"
    public var fontSize: Double = 12
    public var bold = false
    public var italic = false
    public var underline = false
    public var strikethrough = false
    public var foreground: RTFColor?
    public var background: RTFColor?
    /// Points above the baseline (negative: below).
    public var baselineOffset: Double = 0
    /// `\ltrch` and `\rtlch`: an embedding over the characters.
    public var direction = RTFDirection.natural
    public init() {}
}

public struct RTFParagraphStyle: Equatable, Sendable {
    public var alignment: RTFAlignment = .natural
    public var direction = RTFDirection.natural
    public var firstLineIndent: Double = 0
    public var leftIndent: Double = 0
    public var rightIndent: Double = 0
    public var spaceBefore: Double = 0
    public var spaceAfter: Double = 0
    /// RTF's `\sl` with `\slmult1`: a multiple of the line height; zero is single.
    public var lineHeightMultiple: Double = 0
    /// Points; `\slmult0` with a positive `\sl` (at least) or a negative (exactly).
    public var minimumLineHeight: Double = 0
    public var maximumLineHeight: Double = 0
    public var tabs: [RTFTab] = []
    public init() {}
}

/// A stretch of text in one character style.
public struct RTFRun: Equatable, Sendable {
    public var range: Range<Int>      // UTF-16 offsets into `RTFDocument.text`
    public var style: RTFCharacterStyle
    public init(range: Range<Int>, style: RTFCharacterStyle) { self.range = range; self.style = style }
}

/// A paragraph: its range includes the terminating newline, when there is one.
public struct RTFParagraph: Equatable, Sendable {
    public var range: Range<Int>
    public var style: RTFParagraphStyle
    public init(range: Range<Int>, style: RTFParagraphStyle) { self.range = range; self.style = style }
}

public struct RTFDocument: Equatable, Sendable {
    public var text: [UInt16] = []
    public var runs: [RTFRun] = []
    public var paragraphs: [RTFParagraph] = []
    public init() {}
    public var string: String { String(decoding: text, as: UTF16.self) }
}
