// SPDX-License-Identifier: BSD-2-Clause
//
// The attributed-string keys AppKit defines, NSParagraphStyle and NSTextTab
// (PHASE5 T1). Spellings follow Apple's public documentation. A paragraph
// style is an attribute value, so it derives from `OtoAttributeValue` (the
// run array of Foundation's attributed string needs that; see its header).

extension NSAttributedString.Key {
    public static let font = NSAttributedString.Key("NSFont")
    public static let paragraphStyle = NSAttributedString.Key("NSParagraphStyle")
    public static let foregroundColor = NSAttributedString.Key("NSColor")
    public static let backgroundColor = NSAttributedString.Key("NSBackgroundColor")
    public static let underlineStyle = NSAttributedString.Key("NSUnderline")
    public static let strikethroughStyle = NSAttributedString.Key("NSStrikethrough")
    public static let underlineColor = NSAttributedString.Key("NSUnderlineColor")
    public static let strikethroughColor = NSAttributedString.Key("NSStrikethroughColor")
    public static let kern = NSAttributedString.Key("NSKern")
    public static let ligature = NSAttributedString.Key("NSLigature")
    public static let baselineOffset = NSAttributedString.Key("NSBaselineOffset")
    public static let link = NSAttributedString.Key("NSLink")
    public static let toolTip = NSAttributedString.Key("NSToolTip")
    public static let obliqueness = NSAttributedString.Key("NSObliqueness")
    public static let expansion = NSAttributedString.Key("NSExpansion")
    public static let superscript = NSAttributedString.Key("NSSuperScript")
    /// An embedding or override of one direction over a range ("Text writing direction"): an `Int`, 0 left-to-right
    /// embedding, 1 right-to-left embedding, 2 left-to-right override, 3 right-to-left override (Cocoa's
    /// `NSWritingDirection` value plus `NSWritingDirectionFormatType`, as one number rather than an array).
    public static let writingDirection = NSAttributedString.Key("NSWritingDirection")
}

#if OTO_OBJC
@objc(NSTextTab) @objcMembers
#endif
open class NSTextTab: OtoAttributeValue, @unchecked Sendable {
    public typealias TabType = NSTextTabType
    public let location: CGFloat
    public let tabStopType: TabType

    public init(textAlignment alignment: NSTextAlignment, location loc: CGFloat, options: [String: Any] = [:]) {
        location = loc
        switch alignment {
        case .right: tabStopType = .rightTabStopType
        case .center: tabStopType = .centerTabStopType
        default: tabStopType = .leftTabStopType
        }
        super.init()
    }
    public init(type: TabType, location loc: CGFloat) { location = loc; tabStopType = type; super.init() }

    public required init(timeIntervalSinceReferenceDate ti: TimeInterval) { fatalError("a tab is not a date") }
    public required init?(coder: NSCoder) { fatalError("a tab is not coded") }

    public var alignment: NSTextAlignment {
        switch tabStopType { case .rightTabStopType: .right; case .centerTabStopType: .center; default: .left }
    }
    open override func isEqual(_ object: Any?) -> Bool {
        guard let o = object as? NSTextTab else { return false }
        return o.location == location && o.tabStopType == tabStopType
    }
    open override var hash: Int { Int(location * 8) ^ Int(tabStopType.rawValue) }
}

#if OTO_OBJC
@objc(NSParagraphStyle) @objcMembers
#endif
/// What applies to a whole paragraph. Immutable; `NSMutableParagraphStyle`
/// changes. Compared by value, so adjacent paragraphs with equal styles share
/// a run.
open class NSParagraphStyle: OtoAttributeValue, NSMutableCopying, @unchecked Sendable {
    public typealias LineBreakMode = NSLineBreakMode

    public internal(set) var lineSpacing: CGFloat = 0
    public internal(set) var paragraphSpacing: CGFloat = 0
    public internal(set) var paragraphSpacingBefore: CGFloat = 0
    public internal(set) var alignment: NSTextAlignment = .natural
    public internal(set) var firstLineHeadIndent: CGFloat = 0
    public internal(set) var headIndent: CGFloat = 0
    /// Positive: the distance from the leading margin; zero or negative: from
    /// the trailing one (Cocoa's rule).
    public internal(set) var tailIndent: CGFloat = 0
    public internal(set) var lineBreakMode: NSLineBreakMode = .byWordWrapping
    public internal(set) var minimumLineHeight: CGFloat = 0
    public internal(set) var maximumLineHeight: CGFloat = 0
    public internal(set) var lineHeightMultiple: CGFloat = 0
    public internal(set) var baseWritingDirection: NSWritingDirection = .natural
    public internal(set) var tabStops: [NSTextTab] = []
    public internal(set) var defaultTabInterval: CGFloat = 0

    public override init() { super.init() }
    public required init(timeIntervalSinceReferenceDate ti: TimeInterval) { fatalError("a style is not a date") }
    public required init?(coder: NSCoder) { fatalError("a style is not coded") }

    private static let shared = NSParagraphStyle()
    /// The default style (left-aligned by language, 28-point tabs).
    public class var `default`: NSParagraphStyle { shared }
    public class func defaultWritingDirection(forLanguage languageName: String?) -> NSWritingDirection { .leftToRight }

    func copyFields(from o: NSParagraphStyle) {
        lineSpacing = o.lineSpacing; paragraphSpacing = o.paragraphSpacing; paragraphSpacingBefore = o.paragraphSpacingBefore
        alignment = o.alignment; firstLineHeadIndent = o.firstLineHeadIndent; headIndent = o.headIndent
        tailIndent = o.tailIndent; lineBreakMode = o.lineBreakMode; minimumLineHeight = o.minimumLineHeight
        maximumLineHeight = o.maximumLineHeight; lineHeightMultiple = o.lineHeightMultiple
        baseWritingDirection = o.baseWritingDirection; tabStops = o.tabStops; defaultTabInterval = o.defaultTabInterval
    }

    open override func copy(with zone: NSZone? = nil) -> Any {
        let c = NSParagraphStyle(); c.copyFields(from: self); return c
    }
    open func mutableCopy(with zone: NSZone? = nil) -> Any {
        let c = NSMutableParagraphStyle(); c.copyFields(from: self); return c
    }

    open override func isEqual(_ object: Any?) -> Bool {
        guard let o = object as? NSParagraphStyle else { return false }
        return o.lineSpacing == lineSpacing && o.paragraphSpacing == paragraphSpacing
            && o.paragraphSpacingBefore == paragraphSpacingBefore && o.alignment == alignment
            && o.firstLineHeadIndent == firstLineHeadIndent && o.headIndent == headIndent
            && o.tailIndent == tailIndent && o.lineBreakMode == lineBreakMode
            && o.minimumLineHeight == minimumLineHeight && o.maximumLineHeight == maximumLineHeight
            && o.lineHeightMultiple == lineHeightMultiple && o.baseWritingDirection == baseWritingDirection
            && o.tabStops == tabStops && o.defaultTabInterval == defaultTabInterval
    }
    open override var hash: Int {
        var h = Int(alignment.rawValue) &* 31 &+ Int(lineBreakMode.rawValue)
        h = h &* 31 &+ Int(headIndent * 4) &+ Int(firstLineHeadIndent * 4) &+ Int(lineSpacing * 4)
        h = h &* 31 &+ tabStops.count
        return h
    }
    open override var description: String { "NSParagraphStyle(alignment: \(alignment.rawValue))" }
}

#if OTO_OBJC
@objc(NSMutableParagraphStyle) @objcMembers
#endif
open class NSMutableParagraphStyle: NSParagraphStyle, @unchecked Sendable {
    public override init() { super.init() }
    public required init(timeIntervalSinceReferenceDate ti: TimeInterval) { fatalError("a style is not a date") }
    public required init?(coder: NSCoder) { fatalError("a style is not coded") }

    open override var lineSpacing: CGFloat { get { super.lineSpacing } set { super.lineSpacing = newValue } }
    open override var paragraphSpacing: CGFloat { get { super.paragraphSpacing } set { super.paragraphSpacing = newValue } }
    open override var paragraphSpacingBefore: CGFloat { get { super.paragraphSpacingBefore } set { super.paragraphSpacingBefore = newValue } }
    open override var alignment: NSTextAlignment { get { super.alignment } set { super.alignment = newValue } }
    open override var firstLineHeadIndent: CGFloat { get { super.firstLineHeadIndent } set { super.firstLineHeadIndent = newValue } }
    open override var headIndent: CGFloat { get { super.headIndent } set { super.headIndent = newValue } }
    open override var tailIndent: CGFloat { get { super.tailIndent } set { super.tailIndent = newValue } }
    open override var lineBreakMode: NSLineBreakMode { get { super.lineBreakMode } set { super.lineBreakMode = newValue } }
    open override var minimumLineHeight: CGFloat { get { super.minimumLineHeight } set { super.minimumLineHeight = newValue } }
    open override var maximumLineHeight: CGFloat { get { super.maximumLineHeight } set { super.maximumLineHeight = newValue } }
    open override var lineHeightMultiple: CGFloat { get { super.lineHeightMultiple } set { super.lineHeightMultiple = newValue } }
    open override var baseWritingDirection: NSWritingDirection { get { super.baseWritingDirection } set { super.baseWritingDirection = newValue } }
    open override var tabStops: [NSTextTab] { get { super.tabStops } set { super.tabStops = newValue } }
    open override var defaultTabInterval: CGFloat { get { super.defaultTabInterval } set { super.defaultTabInterval = newValue } }

    open override func copy(with zone: NSZone? = nil) -> Any {
        let c = NSParagraphStyle(); c.copyFields(from: self); return c
    }
    public func addTabStop(_ anObject: NSTextTab) {
        tabStops = (tabStops.filter { $0.location != anObject.location } + [anObject]).sorted { $0.location < $1.location }
    }
    public func removeTabStop(_ anObject: NSTextTab) { tabStops.removeAll { $0 == anObject } }
}
