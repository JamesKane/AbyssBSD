// SPDX-License-Identifier: BSD-2-Clause
//
// NSFontManager (PHASE5 T1): converts fonts by trait, size and family, keeps
// the font the font panel and the Format menu act on, and sends
// `changeFont:` up the responder chain. The theme ships two families (the
// interface family under Jaguar's name "Lucida Grande", and the fixed-pitch
// "Monaco"), in regular and bold; italic is the text system's slant.

@_spi(Otorongo) internal import Appearance

public struct NSFontTraitMask: OptionSet, Sendable {
    public let rawValue: UInt
    public init(rawValue: UInt) { self.rawValue = rawValue }
    public static let italicFontMask = NSFontTraitMask(rawValue: 1)
    public static let boldFontMask = NSFontTraitMask(rawValue: 2)
    public static let unboldFontMask = NSFontTraitMask(rawValue: 4)
    public static let nonStandardCharacterSetFontMask = NSFontTraitMask(rawValue: 8)
    public static let narrowFontMask = NSFontTraitMask(rawValue: 0x10)
    public static let expandedFontMask = NSFontTraitMask(rawValue: 0x20)
    public static let condensedFontMask = NSFontTraitMask(rawValue: 0x40)
    public static let smallCapsFontMask = NSFontTraitMask(rawValue: 0x80)
    public static let posterFontMask = NSFontTraitMask(rawValue: 0x100)
    public static let compressedFontMask = NSFontTraitMask(rawValue: 0x200)
    public static let fixedPitchFontMask = NSFontTraitMask(rawValue: 0x400)
    public static let unitalicFontMask = NSFontTraitMask(rawValue: 0x1000000)
}

#if OTO_OBJC
@objc(NSFontManager) @objcMembers
#endif
@Responder
@MainActor
open class NSFontManager: NSObject {
    private static let shared_ = NSFontManager()
    open class func shared() -> NSFontManager { shared_ }

    open weak var target: AnyObject?
    open var action: Selector = "changeFont:"

    private var selected: NSFont?
    open private(set) var isMultiple = false
    /// What the next trait or size change applies to.
    open var selectedFont: NSFont? { selected }

    open func setSelectedFont(_ font: NSFont, isMultiple flag: Bool) {
        selected = font
        isMultiple = flag
    }

    // MARK: What there is

    open var availableFontFamilies: [String] { ["Lucida Grande", "Monaco"] }
    open var availableFonts: [String] {
        ["LucidaGrande", "LucidaGrande-Bold", "LucidaGrande-Italic", "LucidaGrande-BoldItalic",
         "Monaco", "Monaco-Bold", "Monaco-Italic", "Monaco-BoldItalic"]
    }

    open func availableMembers(ofFontFamily family: String) -> [[Any]] {
        guard let role = Self.role(ofFamily: family) else { return [] }
        return [(false, false, "Regular", 5), (true, false, "Bold", 9), (false, true, "Italic", 5), (true, true, "Bold Italic", 9)].map { b, i, label, weight in
            [NSFont.name(role: role, bold: b, italic: i), label, weight, NSFontTraitMask(b, i).rawValue]
        }
    }

    open func availableFonts(withTraits traits: NSFontTraitMask) -> [String] {
        availableFonts.filter { name in
            guard let f = NSFont(name: name, size: 12) else { return false }
            return Self.satisfies(f, traits)
        }
    }

    private static func role(ofFamily family: String) -> TextRole? {
        switch family.lowercased() {
        case "lucida grande", "lucidagrande", "helvetica", "system font", "noto sans": .interface
        case "monaco", "courier", "courier new", "menlo", "dejavu sans mono": .mono
        default: nil
        }
    }

    private static func satisfies(_ f: NSFont, _ t: NSFontTraitMask) -> Bool {
        if t.contains(.boldFontMask), !f.isBold { return false }
        if t.contains(.unboldFontMask), f.isBold { return false }
        if t.contains(.italicFontMask), !f.isItalic { return false }
        if t.contains(.unitalicFontMask), f.isItalic { return false }
        if t.contains(.fixedPitchFontMask), !f.isFixedPitch { return false }
        return true
    }

    // MARK: Looking at a font

    open func traits(of font: NSFont) -> NSFontTraitMask {
        var t = NSFontTraitMask(font.isBold, font.isItalic)
        if !font.isBold { t.insert(.unboldFontMask) }
        if !font.isItalic { t.insert(.unitalicFontMask) }
        if font.isFixedPitch { t.insert(.fixedPitchFontMask) }
        return t
    }

    open func weight(of font: NSFont) -> Int { font.isBold ? 9 : 5 }

    open func font(withFamily family: String, traits: NSFontTraitMask, weight: Int, size: CGFloat) -> NSFont? {
        guard let role = Self.role(ofFamily: family) else { return nil }
        let bold = traits.contains(.boldFontMask) || (!traits.contains(.unboldFontMask) && weight >= 9)
        let italic = traits.contains(.italicFontMask)
        return NSFont(role: role, bold: bold, size: size, name: NSFont.name(role: role, bold: bold, italic: italic), italic: italic)
    }

    // MARK: Converting

    open func convert(_ font: NSFont, toHaveTrait trait: NSFontTraitMask) -> NSFont {
        var bold = font.isBold, italic = font.isItalic
        if trait.contains(.boldFontMask) { bold = true }
        if trait.contains(.unboldFontMask) { bold = false }
        if trait.contains(.italicFontMask) { italic = true }
        if trait.contains(.unitalicFontMask) { italic = false }
        return font.varying(bold: bold, italic: italic)
    }

    open func convert(_ font: NSFont, toNotHaveTrait trait: NSFontTraitMask) -> NSFont {
        var bold = font.isBold, italic = font.isItalic
        if trait.contains(.boldFontMask) { bold = false }
        if trait.contains(.unboldFontMask) { bold = true }
        if trait.contains(.italicFontMask) { italic = false }
        if trait.contains(.unitalicFontMask) { italic = true }
        return font.varying(bold: bold, italic: italic)
    }

    open func convert(_ font: NSFont, toSize size: CGFloat) -> NSFont { font.varying(bold: font.isBold, italic: font.isItalic, size: size) }

    open func convert(_ font: NSFont, toFamily family: String) -> NSFont {
        guard let role = Self.role(ofFamily: family) else { return font }
        return NSFont(role: role, bold: font.isBold, size: font.pointSize,
                      name: NSFont.name(role: role, bold: font.isBold, italic: font.isItalic), italic: font.isItalic)
    }

    open func convertWeight(_ upFlag: Bool, of font: NSFont) -> NSFont { font.varying(bold: upFlag, italic: font.isItalic) }

    /// Convert `font` the way the last request said (`addFontTrait:` and the like).
    open func convert(_ font: NSFont) -> NSFont {
        switch pending {
        case .none: return font
        case .addTrait(let t): return convert(font, toHaveTrait: t)
        case .removeTrait(let t): return convert(font, toNotHaveTrait: t)
        case .size(let s): return convert(font, toSize: s)
        case .biggerBy(let d): return convert(font, toSize: max(1, font.pointSize + d))
        case .weight(let up): return convertWeight(up, of: font)
        case .family(let f): return convert(font, toFamily: f)
        case .face(let b, let i): return font.varying(bold: b, italic: i)
        }
    }

    private enum Request { case none, addTrait(NSFontTraitMask), removeTrait(NSFontTraitMask), size(CGFloat), biggerBy(CGFloat), weight(Bool), family(String), face(bold: Bool, italic: Bool) }
    private var pending = Request.none

    // MARK: Menu actions: each says how to convert, then asks the first responder

    private func request(_ r: Request) {
        pending = r
        sendAction()
    }

    /// Send `changeFont:` to the target, or up the responder chain from the first responder.
    @discardableResult
    open func sendAction() -> Bool { NSApplication.shared.sendAction(action, to: target, from: self) }

    /// A menu item's tag is a trait mask (Format ▸ Font ▸ Bold is `boldFontMask`).
    @IBAction open func addFontTrait(_ sender: Any?) {
        guard let tag = (sender as? NSMenuItem)?.tag ?? (sender as? NSControl)?.tag else { return }
        request(.addTrait(NSFontTraitMask(rawValue: UInt(tag))))
    }
    @IBAction open func removeFontTrait(_ sender: Any?) {
        guard let tag = (sender as? NSMenuItem)?.tag ?? (sender as? NSControl)?.tag else { return }
        request(.removeTrait(NSFontTraitMask(rawValue: UInt(tag))))
    }
    @IBAction open func modifyFont(_ sender: Any?) {
        // A tag of 1 makes the font bigger, 2 smaller, by a point; 3 heavier, 4 lighter.
        switch (sender as? NSMenuItem)?.tag ?? (sender as? NSControl)?.tag ?? 0 {
        case 1: request(.biggerBy(1))
        case 2: request(.biggerBy(-1))
        case 3: request(.weight(true))
        case 4: request(.weight(false))
        default: break
        }
    }
    open func setSize(_ size: CGFloat) { request(.size(size)) }

    /// Format ▸ Font ▸ Show Fonts.
    @IBAction open func orderFrontFontPanel(_ sender: Any?) {
        let panel = NSFontPanel.shared
        if let f = selectedFont { panel.setPanelFont(f, isMultiple: isMultiple) }
        panel.orderFront(sender)
    }
    open func setFamily(_ family: String) { request(.family(family)) }
    /// Ask for the face (Regular, Bold, Italic or Bold Italic) of the font's own family.
    open func setFace(bold: Bool, italic: Bool) { request(.face(bold: bold, italic: italic)) }
}

extension NSFontTraitMask {
    init(_ bold: Bool, _ italic: Bool) {
        var m: NSFontTraitMask = []
        if bold { m.insert(.boldFontMask) }
        if italic { m.insert(.italicFontMask) }
        self = m
    }
}
