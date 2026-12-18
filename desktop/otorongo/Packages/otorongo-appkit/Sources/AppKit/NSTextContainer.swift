// SPDX-License-Identifier: BSD-2-Clause
//
// NSTextContainer (PHASE5 T1): the region text flows into. Only a
// rectangle, and only the first container of a layout manager is laid out
// (more may be added; they stay empty). Exclusion paths are kept and not
// yet honoured.

#if OTO_OBJC
@objc(NSTextContainer) @objcMembers
#endif
@MainActor
open class NSTextContainer: NSObject {
    /// A width this large means "doesn't wrap" (Cocoa uses 1e7).
    public static let unboundedSize: CGFloat = 10_000_000

    open var size: NSSize { didSet { if size != oldValue { layoutManager?.textContainerChangedGeometry(self) } } }
    /// Space kept at each side of every line (5 by default).
    open var lineFragmentPadding: CGFloat = 5 { didSet { layoutManager?.textContainerChangedGeometry(self) } }
    open var widthTracksTextView = false
    open var heightTracksTextView = false
    open var exclusionPaths: [NSBezierPath] = []
    open var maximumNumberOfLines = 0 { didSet { layoutManager?.textContainerChangedGeometry(self) } }
    open var lineBreakMode: NSLineBreakMode = .byWordWrapping { didSet { layoutManager?.textContainerChangedGeometry(self) } }
    open var isSimpleRectangularTextContainer: Bool { exclusionPaths.isEmpty }

    open internal(set) weak var layoutManager: NSLayoutManager?
    open weak var textView: NSTextView?

    public init(size: NSSize) { self.size = size; super.init() }
    public convenience override init() {
        self.init(size: NSSize(width: NSTextContainer.unboundedSize, height: NSTextContainer.unboundedSize))
    }

    /// 10.0's spelling of `size`.
    open var containerSize: NSSize { get { size } set { size = newValue } }

    open func replaceLayoutManager(_ newLayoutManager: NSLayoutManager) {
        let old = layoutManager
        old?.removeTextContainer(at: old?.textContainers.firstIndex(where: { $0 === self }) ?? 0)
        newLayoutManager.addTextContainer(self)
    }

    open func containsPoint(_ point: NSPoint) -> Bool { NSRect(origin: .zero, size: size).contains(point) }
}
