// SPDX-License-Identifier: BSD-2-Clause
//
// The font panel (PHASE5 T3): three lists (collection is left out; families,
// faces, sizes), a size field and a preview of the chosen font. Choosing sets
// the font manager's request and sends `changeFont:` as the menus do, so the
// text view that has the keyboard converts its own font
// (`NSFontManager.convert`).
//
// Jaguar's own panel (gallery `font-1`) has a collection column, an action
// pop-up and a sample pane; the one built has the lists and a preview and is
// unverified (`refcheck/appkit-fontpanel.md`).

public import Foundation

@Responder
@MainActor
open class NSFontPanel: NSPanel, NSTableViewDataSource, NSTableViewDelegate {
    public static let shared = NSFontPanel()

    /// The font the panel shows.
    open private(set) var panelFont: NSFont = .systemFont(ofSize: 13)
    open private(set) var isMultiple = false

    static let sizes: [CGFloat] = [9, 10, 11, 12, 13, 14, 18, 24, 36, 48, 64, 72]
    private let families = NSTableView(frame: .zero)
    private let faces = NSTableView(frame: .zero)
    private let sizeList = NSTableView(frame: .zero)
    private let sizeField = NSTextField(string: "13")
    private let preview = NSTextField(labelWithString: "Abc")
    private var familyNames: [String] = []
    private var faceTitles: [(String, Bool, Bool)] = []   // title, bold, italic
    private var syncing = false

    public init() {
        // font-1: a utility window 300 × 222, its lists framed 124 × 138 under their captions.
        super.init(contentRect: NSRect(x: 0, y: 0, width: 300, height: 205),
                   styleMask: [.titled, .closable, .resizable, .utilityWindow], backing: .buffered, defer: false)
        title = "Fonts"
        isReleasedWhenClosed = false
        build()
        setPanelFont(.systemFont(ofSize: 13), isMultiple: false)
    }

    private var scrolls: [NSScrollView] = []
    private var captions: [NSTextField] = []
    private var extras: NSPopUpButton?
    private let pane = _WhitePane(frame: .zero)
    private let paneName = NSTextField(labelWithString: "")
    private let paneDetail = NSTextField(labelWithString: "")

    /// Whether the sample pane shows (font-2; font-1 is without it): the lists give way below it.
    open var _showsPreview = false { didSet { if _showsPreview != oldValue { layoutParts() } } }

    private func column(_ table: NSTableView) {
        let col = NSTableColumn(identifier: NSUserInterfaceItemIdentifier("c"))
        col.width = 107
        table.addTableColumn(col)
        table.headerView = nil
        table.rowHeight = 17
        table.dataSource = self
        table.delegate = self
        let scroll = NSScrollView(frame: NSRect(x: 0, y: 0, width: 124, height: 138))
        scroll.hasVerticalScroller = true
        scroll.borderType = .bezelBorder
        scroll.documentView = table
        contentView!.addSubview(scroll)
        scrolls.append(scroll)
    }

    private func caption(_ text: String) {
        let t = NSTextField(labelWithString: text)
        t.font = NSFont.systemFont(ofSize: 11)
        contentView!.addSubview(t)
        captions.append(t)
    }

    /// Rectangles are the reference's, from the content's top left (the window's origin is x 6).
    private func place(_ x: CGFloat, _ y: CGFloat, _ w: CGFloat, _ h: CGFloat) -> NSRect {
        NSRect(x: x - 6, y: 205 - (y - 17) - h, width: w, height: h)
    }

    private func build() {
        pane.isHidden = true
        contentView!.addSubview(pane)
        for l in [paneName, paneDetail] {
            l.alignment = .center
            l.isHidden = true
            contentView!.addSubview(l)
        }
        paneDetail.textColor = NSColor(calibratedRed: 0.55, green: 0.55, blue: 0.55, alpha: 1)
        caption("Family"); caption("Typeface"); caption("Sizes")
        column(families); column(faces); column(sizeList)
        sizeField.target = self
        sizeField.action = Selector("sizeTyped:")
        contentView!.addSubview(sizeField)
        let pop = NSPopUpButton(frame: .zero, pullsDown: true)
        pop.controlSize = .small
        pop.addItems(withTitles: ["Extras…", "Color…", "Effects…"])
        contentView!.addSubview(pop)
        extras = pop
        layoutParts()
    }

    /// font-1: lists from y 48. font-2: the sample pane (white, y 17-117) over lists from y 148 to 185.
    private func layoutParts() {
        let top: CGFloat = _showsPreview ? 148 : 48, bottom: CGFloat = 186
        let dy = top - 48
        for (c, x) in zip(captions, [11.0, 134.0, 261.0] as [CGFloat]) {
            c.frame = place(x, 28 + dy, 100, 14)
        }
        scrolls[0].frame = place(8, top, 124, bottom - top)
        scrolls[1].frame = place(132, top, 124, bottom - top)
        scrolls[2].frame = place(259, top + 25, 46, bottom - top - 25)
        sizeField.frame = place(259, top, 45, 23)
        extras?.frame = place(94, 194, 125, 20)
        pane.isHidden = !_showsPreview
        pane.frame = place(6, 17, 300, 101)
        paneName.isHidden = !_showsPreview
        paneDetail.isHidden = !_showsPreview
        paneName.frame = place(6, 55, 300, 17)
        paneDetail.frame = place(6, 92, 300, 15)
        contentView?.needsDisplay = true
    }

    /// Show `font` (from the first responder, as the font manager says).
    open func setPanelFont(_ font: NSFont, isMultiple flag: Bool) {
        panelFont = font
        isMultiple = flag
        syncing = true
        defer { syncing = false }
        let manager = NSFontManager.shared()
        familyNames = manager.availableFontFamilies
        families.reloadData()
        let family = font.familyName ?? ""
        if let i = familyNames.firstIndex(of: family) {
            families.selectRowIndexes(IndexSet(integer: i), byExtendingSelection: false)
        }
        faceTitles = manager.availableMembers(ofFontFamily: family).compactMap { m in
            guard m.count >= 4, let title = m[1] as? String, let t = m[3] as? UInt else { return nil }
            let mask = NSFontTraitMask(rawValue: t)
            return (title, mask.contains(.boldFontMask), mask.contains(.italicFontMask))
        }
        faces.reloadData()
        if let i = faceTitles.firstIndex(where: { $0.1 == font.isBold && $0.2 == font.isItalic }) {
            faces.selectRowIndexes(IndexSet(integer: i), byExtendingSelection: false)
        }
        sizeList.reloadData()
        if let i = Self.sizes.firstIndex(of: font.pointSize) {
            sizeList.selectRowIndexes(IndexSet(integer: i), byExtendingSelection: false)
        } else {
            sizeList.deselectAll(nil)
        }
        sizeField.stringValue = font.pointSize == font.pointSize.rounded() ? String(Int(font.pointSize)) : String(Double(font.pointSize))
        preview.font = font.pointSize > 48 ? font.convertedSize(48) : font
        paneName.stringValue = font.familyName ?? ""
        paneName.font = font.pointSize > 36 ? font.convertedSize(36) : font
        paneDetail.stringValue = "\(font.fontName) \(String(format: "%.1f", Double(font.pointSize)))pt"
    }

    /// Convert `font` as the panel's choice says (what a `changeFont:` handler calls).
    open func panelConvert(_ font: NSFont) -> NSFont { NSFontManager.shared().convert(font) }

    // MARK: Lists

    public func numberOfRows(in tableView: NSTableView) -> Int {
        if tableView === families { return familyNames.count }
        if tableView === faces { return faceTitles.count }
        return Self.sizes.count
    }

    public func tableView(_ tableView: NSTableView, objectValueFor tableColumn: NSTableColumn?, row: Int) -> Any? {
        if tableView === families { return familyNames[row] }
        if tableView === faces { return faceTitles[row].0 }
        return String(Int(Self.sizes[row]))
    }

    public func tableViewSelectionDidChange(_ notification: Notification) {
        guard !syncing, let table = notification.object as? NSTableView else { return }
        let manager = NSFontManager.shared()
        manager.setSelectedFont(panelFont, isMultiple: isMultiple)
        if table === families, families.selectedRow >= 0 {
            manager.setFamily(familyNames[families.selectedRow])
            setPanelFont(manager.convert(panelFont), isMultiple: isMultiple)
        } else if table === faces, faces.selectedRow >= 0 {
            let f = faceTitles[faces.selectedRow]
            manager.setFace(bold: f.1, italic: f.2)
            setPanelFont(manager.convert(panelFont), isMultiple: isMultiple)
        } else if table === sizeList, sizeList.selectedRow >= 0 {
            manager.setSize(Self.sizes[sizeList.selectedRow])
            setPanelFont(manager.convert(panelFont), isMultiple: isMultiple)
        }
    }

    @IBAction func sizeTyped(_ sender: Any?) {
        let v = CGFloat(sizeField.doubleValue)
        guard v >= 1, v <= 999 else { NSApplication.shared._beep(); setPanelFont(panelFont, isMultiple: isMultiple); return }
        let manager = NSFontManager.shared()
        manager.setSelectedFont(panelFont, isMultiple: isMultiple)
        manager.setSize(v)
        setPanelFont(manager.convert(panelFont), isMultiple: isMultiple)
    }

    open override func orderFront(_ sender: Any?) {
        if frame.origin == .zero { center() }
        super.orderFront(sender)
    }
}

extension NSFont {
    fileprivate func convertedSize(_ size: CGFloat) -> NSFont { varying(bold: isBold, italic: isItalic, size: size) }
}

/// The sample pane's white.
final class _WhitePane: NSView {
    override var isFlipped: Bool { true }
    override func draw(_ dirtyRect: NSRect) {
        guard let c = NSGraphicsContext.current?.cgContext else { return }
        c.setFillColor(CGColor(gray: 1, alpha: 1))
        c.fill(bounds)
    }
}
