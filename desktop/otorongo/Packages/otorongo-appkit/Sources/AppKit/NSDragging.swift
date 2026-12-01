// SPDX-License-Identifier: BSD-2-Clause
//
// Drag and drop (PHASE4 S5.5), in Apple's current shape: a view begins a
// session with dragging items; views and windows registered for a type on
// the drag pasteboard are asked, as the pointer crosses them, what a drop
// would do. The drag pasteboard is the process's own.
//
// **Where the window system doesn't carry a drag,** the application follows
// the pointer itself: it can be dropped only on the application's own
// windows. That is what is here; the Wayland transport is separate.
//
// `NSView` and `NSWindow` are destinations, and a view overrides the
// methods, as Apple's `NSView` conforms. A window passes them to its
// delegate when that is a destination.
//
// **Not there:** file promises, spring loading, dragging formations and
// the enumeration of a session's items, drag images, modifier keys changing
// the operation, periodic updates while the pointer rests, and tables' and
// outlines' own dragging. **Unverified:** the enums' values, and the order a
// single operation is taken in when a destination answers with several.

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

    var _writer: any NSPasteboardWriting { writer }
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
    /// Held while the drag lasts.
    private let source: any NSDraggingSource
    private let image: NSImage?
    let draggingSourceOperationMask: NSDragOperation
    private weak var destination: (NSResponder & NSDraggingDestination)?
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
    var draggingSequenceNumber: Int { session.draggingSequenceNumber }
    func slideDraggedImage(to screenPoint: NSPoint) {}

    private init(items: [NSDraggingItem], source: any NSDraggingSource, at point: NSPoint) {
        let pasteboard = NSPasteboard(name: .drag)
        pasteboard.clearContents()
        _ = pasteboard.writeObjects(items.map(\._writer))
        Self.number += 1
        session = NSDraggingSession(pasteboard: pasteboard, number: Self.number, at: point)
        self.source = source
        image = items.first?._contents as? NSImage
        numberOfValidItemsForDrop = items.count
        draggingSourceOperationMask = source.draggingSession(session, sourceOperationMaskFor: .withinApplication)
    }

    /// Begin one; with another under way, the session returned goes nowhere.
    static func begin(items: [NSDraggingItem], source: any NSDraggingSource, at point: NSPoint) -> NSDraggingSession {
        let drag = _Drag(items: items, source: source, at: point)
        guard current == nil else { return drag.session }
        current = drag
        // "The actual drag begins at the next turn of the run loop."
        _onNextLoopTurn { [weak drag] in
            guard let drag, current === drag else { return }
            drag.source.draggingSession(drag.session, willBeginAt: drag.session.draggingLocation)
        }
        return drag.session
    }

    // MARK: Over destinations

    /// The deepest view at `point` registered for something dragged, or
    /// failing one, its window.
    private func destination(in window: NSWindow, at point: NSPoint) -> (NSResponder & NSDraggingDestination)? {
        var view = window._view(at: point)
        while let candidate = view {
            if takes(candidate.registeredDraggedTypes) { return candidate }
            view = candidate.superview
        }
        return takes(window._registeredDraggedTypes) ? window : nil
    }

    private func takes(_ types: [NSPasteboard.PasteboardType]) -> Bool {
        !types.isEmpty && draggingPasteboard.availableType(from: types) != nil
    }

    /// One operation of those both ends allow.
    private func one(of answer: NSDragOperation) -> NSDragOperation {
        let allowed = answer.intersection(draggingSourceOperationMask)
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
        source.draggingSession(session, endedAt: session.draggingLocation, operation: done)
    }

    // MARK: Following the pointer ourselves

    /// An event while the application follows the drag; true if the drag
    /// took it.
    func follow(_ event: NSEvent) -> Bool {
        switch event.type {
        case .leftMouseDragged, .leftMouseUp, .mouseMoved:
            guard let from = event.window else { return true }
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
                source.draggingSession(session, movedTo: screen)
            }
            return true
        case .keyDown:
            if event.charactersIgnoringModifiers == "\u{1b}" {
                leave()
                end([])
            }
            return true
        case .keyUp, .leftMouseDown:
            return true
        default:
            return false
        }
    }
}
