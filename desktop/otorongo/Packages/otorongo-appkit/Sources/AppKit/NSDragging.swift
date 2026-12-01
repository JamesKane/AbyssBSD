// SPDX-License-Identifier: BSD-2-Clause
//
// Drag and drop (PHASE4 S5.5), in Apple's current shape: a view begins a
// session with dragging items; views and windows registered for a type on
// the drag pasteboard are asked, as the pointer crosses them, what a drop
// would do. The drag pasteboard is the process's own.
//
// **The window system carries a drag** where it can (WaylandDragging.swift):
// then it may be dropped on another application's window, and others' drags
// come to ours. Where it can't (offscreen), the application follows the
// pointer itself, over its own windows.
//
// A drag of our own is read from the pasteboard here, never back through the
// window system. Another application's is read when the destination asks, as
// the selection is: bounded, in time and size.
//
// `NSView` is a destination, and a view overrides the methods, as Apple's
// conforms. `NSWindow` isn't: a registered window is answered for by its
// subclass or its delegate, whichever is a destination.
//
// **Not there:** file promises, spring loading, dragging formations and
// the enumeration of a session's items, a drag image of more than the first
// item's, modifier keys changing the operation, periodic updates while the
// pointer rests, and tables' and outlines' own dragging. A drag carried by
// the window system tells its source neither where it is nor where it ended
// (Wayland says neither): `movedTo` isn't sent, and `endedAt` has where it
// began. **Proposed:** that to the window system a drag copies or moves
// (`link`, `generic` and `private` travel as a copy, `delete` as a move).
// **Unverified:** the enums' values, and the order a single operation is
// taken in when a destination answers with several.

@_spi(Otorongo) internal import OtoPlatform

/// What a destination is told of the drag over it.
public protocol NSDraggingInfo: AnyObject {
    @MainActor var draggingDestinationWindow: NSWindow? { get }
    @MainActor var draggingSourceOperationMask: NSDragOperation { get }
    /// In the destination window's base coordinates.
    @MainActor var draggingLocation: NSPoint { get }
    @MainActor var draggedImageLocation: NSPoint { get }
    @MainActor var draggedImage: NSImage? { get }
    @MainActor var draggingPasteboard: NSPasteboard { get }
    /// Nil for a drag from another application.
    @MainActor var draggingSource: Any? { get }
    @MainActor var draggingSequenceNumber: Int { get }
    @MainActor var numberOfValidItemsForDrop: Int { get set }
    @MainActor var animatesToDestination: Bool { get set }
    @MainActor func slideDraggedImage(to screenPoint: NSPoint)
}

/// All optional in Apple's protocol: here each has a default.
public protocol NSDraggingDestination: AnyObject {
    @MainActor func draggingEntered(_ sender: any NSDraggingInfo) -> NSDragOperation
    @MainActor func draggingUpdated(_ sender: any NSDraggingInfo) -> NSDragOperation
    @MainActor func draggingExited(_ sender: (any NSDraggingInfo)?)
    @MainActor func prepareForDragOperation(_ sender: any NSDraggingInfo) -> Bool
    @MainActor func performDragOperation(_ sender: any NSDraggingInfo) -> Bool
    @MainActor func concludeDragOperation(_ sender: (any NSDraggingInfo)?)
    @MainActor func draggingEnded(_ sender: any NSDraggingInfo)
    @MainActor func wantsPeriodicDraggingUpdates() -> Bool
    @MainActor func updateDraggingItemsForDrag(_ sender: (any NSDraggingInfo)?)
}

@MainActor extension NSDraggingDestination {
    public func draggingEntered(_ sender: any NSDraggingInfo) -> NSDragOperation { [] }
    /// What `draggingEntered(_:)` answered stands.
    public func draggingUpdated(_ sender: any NSDraggingInfo) -> NSDragOperation {
        (sender as? _Drag)?.enteredOperation ?? []
    }
    public func draggingExited(_ sender: (any NSDraggingInfo)?) {}
    public func prepareForDragOperation(_ sender: any NSDraggingInfo) -> Bool { true }
    public func performDragOperation(_ sender: any NSDraggingInfo) -> Bool { false }
    public func concludeDragOperation(_ sender: (any NSDraggingInfo)?) {}
    public func draggingEnded(_ sender: any NSDraggingInfo) {}
    public func wantsPeriodicDraggingUpdates() -> Bool { true }
    public func updateDraggingItemsForDrag(_ sender: (any NSDraggingInfo)?) {}
}

/// Who a drag comes from. The first method is required, as it is on a Mac.
public protocol NSDraggingSource: AnyObject {
    @MainActor func draggingSession(_ session: NSDraggingSession,
                                    sourceOperationMaskFor context: NSDraggingContext) -> NSDragOperation
    @MainActor func draggingSession(_ session: NSDraggingSession, willBeginAt screenPoint: NSPoint)
    @MainActor func draggingSession(_ session: NSDraggingSession, movedTo screenPoint: NSPoint)
    @MainActor func draggingSession(_ session: NSDraggingSession, endedAt screenPoint: NSPoint,
                                    operation: NSDragOperation)
    @MainActor func ignoreModifierKeys(for session: NSDraggingSession) -> Bool
}

@MainActor extension NSDraggingSource {
    public func draggingSession(_ session: NSDraggingSession, willBeginAt screenPoint: NSPoint) {}
    public func draggingSession(_ session: NSDraggingSession, movedTo screenPoint: NSPoint) {}
    public func draggingSession(_ session: NSDraggingSession, endedAt screenPoint: NSPoint,
                                operation: NSDragOperation) {}
    public func ignoreModifierKeys(for session: NSDraggingSession) -> Bool { false }
}

/// A drag handed to the window system.
@_spi(Otorongo)
@MainActor
public struct _CarriedDrag {
    public let window: NSWindow
    /// The pasteboard types it offers.
    public let types: [String]
    public let operations: NSDragOperation
    public let image: NSImage?
    public let imageSize: NSSize
    public let data: @MainActor (String) -> Data?
    /// Told once, with what was done.
    public let ended: @MainActor (NSDragOperation) -> Void
}

/// Another application's data, read through the window system when asked
/// for, on the thread that serves it.
private final class _DraggedData: PasteboardSystem, @unchecked Sendable {
    private let get: @MainActor @Sendable (String) -> Data?
    /// Which isn't always the process's first (WaylandPasteboard.swift).
    private let home: ServingThread

    @MainActor init(_ get: @escaping @MainActor @Sendable (String) -> Data?) {
        self.get = get
        home = ServingThread()
    }

    func publish(types: [String], data: @escaping @Sendable (String) -> Data?) {}

    func read(type: String) -> Data? {
        home.ask(within: 1, abandon: { (_: Data) in }) { [get] in get(type) }
    }
}

/// One thing being dragged.
#if OTO_OBJC
@objc(NSDraggingItem) @objcMembers
#endif
@MainActor
open class NSDraggingItem: NSObject {
    /// What goes on the pasteboard.
    public let item: Any
    private let writer: any NSPasteboardWriting
    open var draggingFrame = NSRect.zero
    private(set) var _contents: Any?

    public init(pasteboardWriter: any NSPasteboardWriting) {
        writer = pasteboardWriter
        item = pasteboardWriter
        super.init()
    }

    open func setDraggingFrame(_ frame: NSRect, contents: Any?) {
        draggingFrame = frame
        _contents = contents
    }

    /// Where the item's image components come from; asked each time they are
    /// wanted.
    open var imageComponentsProvider: (() -> [NSDraggingImageComponent])?

    /// The components the image is made from, or nil with no provider.
    open var imageComponents: [NSDraggingImageComponent]? { imageComponentsProvider?() }

    /// The picture dragged: the contents given, else the components
    /// composited in the item's frame.
    var _image: NSImage? {
        if let image = _contents as? NSImage { return image }
        guard let parts = imageComponents, !parts.isEmpty,
              draggingFrame.width >= 1, draggingFrame.height >= 1 else { return nil }
        let image = NSImage(size: draggingFrame.size)
        image.lockFocus()
        for part in parts {
            if let picture = part.contents as? NSImage { picture._draw(upright: part.frame, flipped: false) }
        }
        image.unlockFocus()
        return image
    }

    var _writer: any NSPasteboardWriting { writer }
}

extension NSDraggingItem {
    /// What names an image component: the keys Apple gives meaning to
    /// (`icon`, a picture; `label`, a textual label, a file's name say), or
    /// one's own. **Unverified:** the strings of the two keys, which the
    /// pages don't give.
    public struct ImageComponentKey: RawRepresentable, Hashable, Sendable {
        public var rawValue: String
        public init(rawValue: String) { self.rawValue = rawValue }
        public init(_ rawValue: String) { self.rawValue = rawValue }
        public static let icon = ImageComponentKey(rawValue: "NSDraggingImageComponentIconKey")
        public static let label = ImageComponentKey(rawValue: "NSDraggingImageComponentLabelKey")
    }
}

/// One named picture of a dragged item's image, with where it goes in the
/// item's frame (its coordinates, from {0, 0}).
#if OTO_OBJC
@objc(NSDraggingImageComponent) @objcMembers
#endif
@MainActor
open class NSDraggingImageComponent: NSObject {
    open var key: NSDraggingItem.ImageComponentKey
    /// Typically an image.
    open var contents: Any?
    open var frame = NSRect.zero

    public init(key: NSDraggingItem.ImageComponentKey) {
        self.key = key
        super.init()
    }
}

/// A drag under way, as its source sees it.
#if OTO_OBJC
@objc(NSDraggingSession) @objcMembers
#endif
@MainActor
open class NSDraggingSession: NSObject {
    public let draggingPasteboard: NSPasteboard
    public let draggingSequenceNumber: Int
    /// Where the pointer is, on the screen.
    open fileprivate(set) var draggingLocation: NSPoint
    open var draggingLeaderIndex = 0
    open var animatesToStartingPositionsOnCancelOrFail = true

    fileprivate init(pasteboard: NSPasteboard, number: Int, at point: NSPoint) {
        draggingPasteboard = pasteboard
        draggingSequenceNumber = number
        draggingLocation = point
        super.init()
    }
}

/// The drag under way: there is one at most.
@MainActor
final class _Drag: NSDraggingInfo {
    private(set) static var current: _Drag?
    private static var number = 0

    let session: NSDraggingSession
    /// Held while the drag lasts; nil for another application's.
    private let source: (any NSDraggingSource)?
    /// Whether the window system follows the pointer.
    private(set) var carried = false
    /// What a drop on one of our own windows did, until the window system
    /// says the drag is over.
    private var done: NSDragOperation?
    /// What the source allows another application.
    private var outsideMask: NSDragOperation = []
    private let image: NSImage?
    let draggingSourceOperationMask: NSDragOperation
    private weak var destination: (any NSDraggingDestination)?
    private(set) var enteredOperation: NSDragOperation = []
    /// What a drop here would do: one operation, or none.
    private(set) var operation: NSDragOperation = []

    private(set) weak var draggingDestinationWindow: NSWindow?
    private(set) var draggingLocation = NSPoint.zero
    var numberOfValidItemsForDrop: Int
    var animatesToDestination = false

    var draggedImageLocation: NSPoint { draggingLocation }
    var draggedImage: NSImage? { image }
    var draggingPasteboard: NSPasteboard { session.draggingPasteboard }
    var draggingSource: Any? { source }
    var isForeign: Bool { source == nil }
    var draggingSequenceNumber: Int { session.draggingSequenceNumber }
    func slideDraggedImage(to screenPoint: NSPoint) {}

    /// The drag pasteboard, empty, for a data source to write rows to before
    /// the drag begins (the older way). Nothing may touch it while a drag is
    /// under way: callers look first.
    static func emptiedPasteboard() -> NSPasteboard {
        let pasteboard = NSPasteboard(name: .drag)
        pasteboard._holdForeign([], from: nil)
        pasteboard.clearContents()
        return pasteboard
    }

    /// With `keeping`, the pasteboard already holds what is dragged (written
    /// by the data source of a table) and is left as it is.
    private init(items: [NSDraggingItem], source: any NSDraggingSource, at point: NSPoint, keeping: Bool) {
        let pasteboard = NSPasteboard(name: .drag)
        if !keeping {
            pasteboard._holdForeign([], from: nil)
            pasteboard.clearContents()
            _ = pasteboard.writeObjects(items.map(\._writer))
        }
        Self.number += 1
        session = NSDraggingSession(pasteboard: pasteboard, number: Self.number, at: point)
        self.source = source
        image = items.first?._image
        numberOfValidItemsForDrop = keeping ? max(1, pasteboard.pasteboardItems?.count ?? 1) : items.count
        draggingSourceOperationMask = source.draggingSession(session, sourceOperationMaskFor: .withinApplication)
        outsideMask = source.draggingSession(session, sourceOperationMaskFor: .outsideApplication)
    }

    /// Another application's, over one of our windows, offering `types`,
    /// which `read` gets when asked.
    private init(types: [String], allowing mask: NSDragOperation,
                 read: @escaping @MainActor @Sendable (String) -> Data?) {
        let pasteboard = NSPasteboard(name: .drag)
        // As another program's selection is held: read when asked for, and a
        // list of URLs read as one item each.
        pasteboard._holdForeign(types, from: _DraggedData(read))
        Self.number += 1
        session = NSDraggingSession(pasteboard: pasteboard, number: Self.number, at: .zero)
        source = nil
        image = nil
        numberOfValidItemsForDrop = types.isEmpty ? 0 : 1
        draggingSourceOperationMask = mask
        carried = true
    }

    /// Begin one; with another under way, the session returned goes nowhere.
    static func begin(items: [NSDraggingItem], source: any NSDraggingSource, at point: NSPoint,
                      from window: NSWindow?, keepingPasteboard: Bool = false) -> NSDraggingSession {
        // With one under way nothing is touched: the pasteboard is its.
        guard current == nil else {
            return NSDraggingSession(pasteboard: NSPasteboard(name: .drag), number: number, at: point)
        }
        let drag = _Drag(items: items, source: source, at: point, keeping: keepingPasteboard)
        current = drag
        if let window { drag.carry(from: window, items: items) }
        // "The actual drag begins at the next turn of the run loop."
        _onNextLoopTurn { [weak drag] in
            guard let drag, current === drag else { return }
            drag.source?.draggingSession(drag.session, willBeginAt: drag.session.draggingLocation)
        }
        return drag.session
    }

    // MARK: Over destinations

    /// The deepest view at `point` registered for something dragged, or
    /// failing one, its window.
    private func destination(in window: NSWindow, at point: NSPoint) -> (any NSDraggingDestination)? {
        var view = window._view(at: point)
        while let candidate = view {
            if takes(candidate.registeredDraggedTypes) { return candidate }
            view = candidate.superview
        }
        return takes(window._registeredDraggedTypes) ? window._draggingDestination : nil
    }

    private func takes(_ types: [NSPasteboard.PasteboardType]) -> Bool {
        !types.isEmpty && draggingPasteboard.availableType(from: types) != nil
    }

    /// One operation of those both ends allow.
    private func one(of answer: NSDragOperation) -> NSDragOperation {
        Self.first(of: answer.intersection(draggingSourceOperationMask))
    }

    private static func first(of allowed: NSDragOperation) -> NSDragOperation {
        let order: [NSDragOperation] = [.copy, .move, .link, .generic, .private, .delete]
        return order.first { allowed.contains($0) } ?? []
    }

    /// The pointer is at `point` of `window`, or over none of ours.
    @discardableResult
    func move(to window: NSWindow?, at point: NSPoint) -> NSDragOperation {
        let found = window.flatMap { destination(in: $0, at: point) }
        draggingLocation = point
        if found !== destination {
            let left = destination
            destination = nil
            operation = []
            left?.draggingExited(self)
            // Leaving may have ended the drag.
            guard Self.current === self else { return [] }
            draggingDestinationWindow = window
            destination = found
            enteredOperation = []
            if let found {
                let answer = found.draggingEntered(self)
                enteredOperation = answer
                operation = one(of: answer)
            }
        } else if let found {
            draggingDestinationWindow = window
            operation = one(of: found.draggingUpdated(self))
        } else {
            draggingDestinationWindow = window
            operation = []
        }
        return operation
    }

    /// The button came up: the destination takes the drop, or doesn't. What
    /// was done.
    func drop() -> NSDragOperation {
        guard let destination, !operation.isEmpty else {
            leave()
            return []
        }
        let wanted = operation
        guard destination.prepareForDragOperation(self), destination.performDragOperation(self) else { return [] }
        destination.concludeDragOperation(self)
        return wanted
    }

    /// Leave the destination there is: it hears no more.
    private func leave() {
        let left = destination
        destination = nil
        operation = []
        left?.draggingExited(self)
    }

    /// Over, with what was done: both ends hear.
    func end(_ done: NSDragOperation) {
        guard Self.current === self else { return }
        Self.current = nil
        destination?.draggingEnded(self)
        destination = nil
        source?.draggingSession(session, endedAt: session.draggingLocation, operation: done)
    }

    // MARK: Carried by the window system

    /// Ask the window system to carry this drag out of `window`.
    private func carry(from window: NSWindow, items: [NSDraggingItem]) {
        let pasteboard = draggingPasteboard
        // By the connection the window is on, which had the press.
        carried = (window._ownProvider ?? NSApplication.shared._backend)._startDrag(_CarriedDrag(
            window: window, types: (pasteboard.types ?? []).map(\.rawValue),
            // Our own drop needs an action to finish by, whatever others may do.
            operations: outsideMask.union(draggingSourceOperationMask),
            image: image, imageSize: items.first?.draggingFrame.size ?? .zero,
            // What is asked for through the window system is for another
            // application: our own drop reads the pasteboard.
            data: { [outsideMask] type in
                // As the selection gives it: for a URL type, every item's.
                outsideMask.isEmpty ? nil : pasteboard.dataForOthers(NSPasteboard.PasteboardType(type))
            },
            ended: { [weak self] operations in self?.systemEnded(operations) }))
    }

    /// The window system says our drag is over, and what was done with it.
    private func systemEnded(_ operations: NSDragOperation) {
        guard !operations.isEmpty else { return end([]) }
        // A drop of our own knows which operation it was. Another's is only
        // what others were let do: a source told `.move` deletes its own.
        let allowed = WaylandDragging.operations(WaylandDragging.actions(outsideMask))
        end(done ?? Self.first(of: operations.intersection(allowed).intersection(outsideMask)))
    }

    /// The pointer of a carried drag is at `point` of `window`.
    func systemMoved(to window: NSWindow?, at point: NSPoint) -> NSDragOperation {
        move(to: window, at: point)
    }

    /// It left our windows.
    func systemLeft() {
        move(to: nil, at: .zero)
        if isForeign, Self.current === self { forget() }
    }

    /// It was dropped on one of ours: what was done.
    func systemDropped() -> NSDragOperation {
        let result = drop()
        if isForeign {
            destination?.draggingEnded(self)
            if Self.current === self { forget() }
        } else {
            done = result
        }
        return result
    }

    private func forget() {
        // What wasn't read can't be any more.
        draggingPasteboard._holdForeign([], from: nil)
        destination = nil
        Self.current = nil
    }

    /// Another application's drag came over a window of ours. With one of
    /// our own under way, that one is it.
    static func entered(types: [String], allowing mask: NSDragOperation,
                        read: @escaping @MainActor @Sendable (String) -> Data?) -> _Drag? {
        if let current {
            guard current.isForeign else { return nil }
            current.forget()
        }
        let drag = _Drag(types: types, allowing: mask, read: read)
        current = drag
        return drag
    }

    // MARK: Following the pointer ourselves

    /// An event while the application follows the drag; true if the drag
    /// took it.
    func follow(_ event: NSEvent) -> Bool {
        guard !carried else { return false }
        switch event.type {
        case .leftMouseDragged, .leftMouseUp, .mouseMoved:
            guard let from = event.window else {
                // Its window has gone, say: a release still ends the drag.
                if event.type == .leftMouseUp {
                    leave()
                    end([])
                }
                return true
            }
            let screen = NSPoint(x: from.frame.minX + event.locationInWindow.x,
                                 y: from.frame.minY + event.locationInWindow.y)
            session.draggingLocation = screen
            let over = NSApplication.shared._window(at: screen)
            move(to: over, at: over.map { NSPoint(x: screen.x - $0.frame.minX, y: screen.y - $0.frame.minY) }
                    ?? .zero)
            guard Self.current === self else { return true }
            if event.type == .leftMouseUp {
                end(drop())
            } else {
                source?.draggingSession(session, movedTo: screen)
            }
            return true
        case .keyDown:
            if event.charactersIgnoringModifiers == "\u{1b}" {
                leave()
                end([])
            }
            return true
        case .keyUp:
            return true
        case .leftMouseDown:
            // A new press: the release never reached us, and the drag is over.
            leave()
            end([])
            return false
        default:
            return false
        }
    }
}
