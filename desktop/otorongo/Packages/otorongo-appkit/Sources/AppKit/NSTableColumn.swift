// SPDX-License-Identifier: BSD-2-Clause
//
// NSTableColumn and NSTableHeaderCell (PHASE4 S5.3).
//
// From Apple's pages. A column's starting width (100), least width (10),
// greatest width, and that it is editable are not on those pages. Apple's
// column is an NSUserInterfaceItemIdentification too; its identifier isn't
// optional, which Swift can't make satisfy that protocol, so it doesn't
// conform here.

@_spi(Otorongo) internal import Appearance

/// A string naming a view or a column (10.12 spelling).
public struct NSUserInterfaceItemIdentifier: RawRepresentable, Hashable, Sendable {
    public var rawValue: String
    public init(_ rawValue: String) { self.rawValue = rawValue }
    public init(rawValue: String) { self.rawValue = rawValue }
}

/// What can be named by an identifier.
public protocol NSUserInterfaceItemIdentification: AnyObject {
    @MainActor var identifier: NSUserInterfaceItemIdentifier? { get set }
}

/// The cell that draws a column's header: Jaguar's header, blue for the
/// sorted column (`listheader`, tasks-1 and filemanager-3), the title in
/// 11 points by the cell's alignment: centred, as tasks-1's are, unless set
/// (the Finder's are at the left, filemanager-3).
#if OTO_OBJC
@objc(NSTableHeaderCell) @objcMembers
#endif
@MainActor
open class NSTableHeaderCell: NSTextFieldCell {
    public required init() {
        super.init()
        alignment = .center
        font = NSFont.systemFont(ofSize: NSFont.smallSystemFontSize)
    }

    public override init(textCell string: String) {
        super.init(textCell: string)
        alignment = .center
        font = NSFont.systemFont(ofSize: NSFont.smallSystemFontSize)
    }

    /// How far in from its side a title aligned to one starts, where a
    /// reference puts it elsewhere (the Finder's "Name", filemanager-3).
    @_spi(Otorongo) public var _titleInset: CGFloat?

    /// The column is the one sorted by, while the header draws it.
    var _isSorted = false

    open override func draw(withFrame cellFrame: NSRect, in controlView: NSView) {
        guard let c = NSGraphicsContext.current?.cgContext else { return }
        drawPart("listheader", state: PartState(_isSorted ? .selected : []), in: cellFrame,
                 flipped: controlView.isFlipped, context: c)
        drawInterior(withFrame: cellFrame, in: controlView)
    }

    open override func drawInterior(withFrame cellFrame: NSRect, in controlView: NSView) {
        guard let c = NSGraphicsContext.current?.cgContext else { return }
        drawText(stringValue, in: cellFrame, inset: _titleInset ?? 4,
                 font: font ?? NSFont.systemFont(ofSize: NSFont.smallSystemFontSize),
                 flipped: controlView.isFlipped, context: c)
    }
}

#if OTO_OBJC
@objc(NSTableColumn) @objcMembers
#endif
@MainActor
open class NSTableColumn: NSObject {
    open var identifier: NSUserInterfaceItemIdentifier
    /// The table the column is in.
    open weak var tableView: NSTableView?

    public init(identifier: NSUserInterfaceItemIdentifier) {
        self.identifier = identifier
        super.init()
    }

    /// The column's width, kept between `minWidth` and `maxWidth`. The room
    /// it takes in the table is this and the intercell spacing's width.
    open var width: CGFloat {
        get { _width }
        set {
            let w = max(minWidth, min(newValue, maxWidth))
            guard w != _width else { return }
            _width = w
            tableView?._columnsChanged()
        }
    }
    private var _width: CGFloat = 100

    open var minWidth: CGFloat = 10 { didSet { if _width < minWidth { width = minWidth } } }
    open var maxWidth = CGFloat.greatestFiniteMagnitude { didSet { if _width > maxWidth { width = maxWidth } } }

    open var isHidden = false { didSet { if isHidden != oldValue { tableView?._columnsChanged() } } }
    open var isEditable = true

    open var headerCell = NSTableHeaderCell(textCell: "") { didSet { tableView?._headerChanged() } }

    open var title: String {
        get { headerCell.stringValue }
        set {
            headerCell.stringValue = newValue
            tableView?._headerChanged()
        }
    }

    /// The cell that draws the column's values in a cell-based table
    /// (deprecated by Apple, with cell-based tables). An `NSCell`.
    open var dataCell: Any = NSTextFieldCell(textCell: "") { didSet { tableView?.needsDisplay = true } }
    /// The cell for `row`: `dataCell`, unless a subclass says otherwise.
    open func dataCell(forRow row: Int) -> Any { dataCell }

    /// Clicking the header sorts by this; its sorted order is reversed by a
    /// second click.
    open var sortDescriptorPrototype: NSSortDescriptor?
}
