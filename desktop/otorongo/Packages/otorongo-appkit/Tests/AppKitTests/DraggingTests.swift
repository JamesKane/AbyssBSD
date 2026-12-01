// SPDX-License-Identifier: BSD-2-Clause
//
// Drag and drop within the application (PHASE4 S5.5), followed from its own
// mouse events.

import Foundation
import Testing
@_spi(Otorongo) @testable import AppKit

@MainActor private var log: [String] = []
@MainActor private var held: [AnyObject] = []

/// A view that begins a drag of `text` when dragged in.
@Responder
private class Source: NSView, NSDraggingSource {
    var text = "hello"
    var mask: NSDragOperation = [.copy, .move]
    var session: NSDraggingSession?
    /// What another application may do, where it differs.
    var outside: NSDragOperation?
    var askedForMask = 0
    func draggingSession(_ session: NSDraggingSession,
                         sourceOperationMaskFor context: NSDraggingContext) -> NSDragOperation {
        askedForMask += 1
        return context == .outsideApplication ? outside ?? mask : mask
    }
    func draggingSession(_ session: NSDraggingSession, willBeginAt screenPoint: NSPoint) { log.append("begins") }
    func draggingSession(_ session: NSDraggingSession, endedAt screenPoint: NSPoint, operation: NSDragOperation) {
        log.append("ended \(operation.rawValue)")
    }
    override func mouseDragged(with event: NSEvent) {
        let item = NSDraggingItem(pasteboardWriter: text as NSString)
        item.setDraggingFrame(bounds, contents: nil)
        session = beginDraggingSession(with: [item], event: event, source: self)
    }
    override func mouseUp(with event: NSEvent) { log.append("source mouseUp") }
}

@Responder
private final class DropView: NSView {
    var name = ""
    var answer: NSDragOperation = .copy
    var accepts = true
    var got: String?
    override func draggingEntered(_ sender: any NSDraggingInfo) -> NSDragOperation {
        log.append("\(name) entered")
        return answer
    }
    override func draggingExited(_ sender: (any NSDraggingInfo)?) { log.append("\(name) exited") }
    override func performDragOperation(_ sender: any NSDraggingInfo) -> Bool {
        log.append("\(name) perform")
        got = sender.draggingPasteboard.string(forType: .string)
        return accepts
    }
    override func concludeDragOperation(_ sender: (any NSDraggingInfo)?) { log.append("\(name) concluded") }
    override func draggingEnded(_ sender: any NSDraggingInfo) { log.append("\(name) ended") }
}

@MainActor private func target(_ name: String, _ frame: NSRect, types: [NSPasteboard.PasteboardType] = [.string],
                               in parent: NSView) -> DropView {
    let t = DropView(frame: frame)
    t.name = name
    if !types.isEmpty { t.registerForDraggedTypes(types) }
    parent.addSubview(t)
    return t
}

/// A window with a source at its left, on screen.
@MainActor private func scene() -> (NSWindow, Source) {
    _ = freshApp()
    log = []
    let w = window(NSSize(width: 300, height: 200))
    let source = Source(frame: NSRect(x: 0, y: 0, width: 50, height: 50))
    w.contentView!.addSubview(source)
    w.makeKeyAndOrderFront(nil)
    held += [w, source]
    return (w, source)
}

/// Press in the source and move far enough to begin the drag.
@MainActor private func begin(_ w: NSWindow) {
    NSApp.sendEvent(mouse(.leftMouseDown, NSPoint(x: 10, y: 10), in: w))
    NSApp.sendEvent(mouse(.leftMouseDragged, NSPoint(x: 20, y: 10), in: w))
}

@MainActor private func move(_ w: NSWindow, _ x: CGFloat, _ y: CGFloat) {
    NSApp.sendEvent(mouse(.leftMouseDragged, NSPoint(x: x, y: y), in: w))
}

@MainActor private func release(_ w: NSWindow, _ x: CGFloat, _ y: CGFloat) {
    NSApp.sendEvent(mouse(.leftMouseUp, NSPoint(x: x, y: y), in: w))
}

@MainActor @Suite(.serialized) struct DraggingTests {
    init() { _Drag.current?.end([]) }

    @Test func aDropGivesTheDestinationTheDataAndBothEndsHear() {
        let (w, source) = scene()
        let t = target("t", NSRect(x: 100, y: 0, width: 100, height: 100), in: w.contentView!)
        begin(w)
        #expect(source.session?.draggingPasteboard.name == .drag)
        move(w, 150, 50)
        move(w, 160, 50)
        release(w, 160, 50)
        #expect(log.filter { $0 != "begins" } == ["t entered", "t perform", "t concluded", "t ended", "ended 1"])
        #expect(t.got == "hello")
        #expect(_Drag.current == nil)
        // The next press is an ordinary one.
        log = []
        click(NSPoint(x: 10, y: 10), in: w)
        #expect(log == ["source mouseUp"])
    }

    @Test func theDeepestRegisteredViewIsAskedAndLeavingIsSaid() {
        let (w, _) = scene()
        let outer = target("outer", NSRect(x: 100, y: 0, width: 150, height: 150), in: w.contentView!)
        _ = target("deaf", NSRect(x: 0, y: 0, width: 50, height: 50), types: [], in: outer)
        _ = target("other", NSRect(x: 50, y: 0, width: 50, height: 50), types: [.fileURL], in: outer)
        _ = target("inner", NSRect(x: 100, y: 0, width: 50, height: 50), in: outer)
        begin(w)
        // Over a view that registers nothing, and one for another type, the
        // view around them is asked.
        move(w, 110, 10)
        move(w, 170, 10)
        #expect(log.filter { $0 != "begins" } == ["outer entered"])
        move(w, 220, 10)
        move(w, 60, 180)
        #expect(log.filter { $0 != "begins" } == ["outer entered", "outer exited", "inner entered", "inner exited"])
        release(w, 60, 180)
        #expect(log.last == "ended 0")
    }

    @Test func theOperationIsOneBothAllowAndARefusalDoesNothing() {
        let (w, source) = scene()
        let t = target("t", NSRect(x: 100, y: 0, width: 100, height: 100), in: w.contentView!)
        t.answer = [.move, .link]
        begin(w)
        move(w, 150, 50)
        release(w, 150, 50)
        #expect(log.last == "ended \(NSDragOperation.move.rawValue)")
        // Nothing both allow: no drop, and the destination is left.
        log = []
        t.answer = .link
        begin(w)
        move(w, 150, 50)
        release(w, 150, 50)
        #expect(log.filter { $0 != "begins" } == ["t entered", "t exited", "ended 0"])
        // Taken but not done.
        log = []
        t.answer = .copy
        t.accepts = false
        source.mask = .every
        begin(w)
        move(w, 150, 50)
        release(w, 150, 50)
        #expect(log.filter { $0 != "begins" } == ["t entered", "t perform", "t ended", "ended 0"])
    }

    /// A drag is carried by the connection its window is on.
    @Test func aWindowOnAnotherBackendCarriesItsOwnDrags() {
        _ = freshApp()
        let other = OffscreenBackendProvider()
        var carriedBy: [String] = []
        (NSApp._backend as! OffscreenBackendProvider).carriesDrags = { _ in carriedBy.append("app"); return true }
        other.carriesDrags = { _ in carriedBy.append("other"); return true }
        let w = window(NSSize(width: 300, height: 200))
        w._use(other)
        let source = Source(frame: NSRect(x: 0, y: 0, width: 50, height: 50))
        w.contentView!.addSubview(source)
        w.makeKeyAndOrderFront(nil)
        held += [w, source]
        begin(w)
        #expect(carriedBy == ["other"])
        _Drag.current?.end([])
    }

    @Test func escapeCallsTheDragOff() {
        let (w, _) = scene()
        _ = target("t", NSRect(x: 100, y: 0, width: 100, height: 100), in: w.contentView!)
        begin(w)
        move(w, 150, 50)
        NSApp.sendEvent(key("\u{1b}", in: w))
        #expect(log.filter { $0 != "begins" } == ["t entered", "t exited", "ended 0"])
        #expect(_Drag.current == nil)
    }

    @Test func aDragCrossesToAnotherWindowAndOneUnderWayIsTheOnlyOne() {
        let (w, source) = scene()
        let other = window(NSSize(width: 200, height: 200))
        other.setFrameOrigin(NSPoint(x: 600, y: 100))
        other.orderFront(nil)
        held.append(other)
        let t = target("there", NSRect(x: 0, y: 0, width: 100, height: 100), in: other.contentView!)
        begin(w)
        let first = source.session
        // A second while it lasts goes nowhere.
        source.text = "second"
        _ = source.beginDraggingSession(with: [NSDraggingItem(pasteboardWriter: "x" as NSString)],
                                        event: mouse(.leftMouseDragged, .zero, in: w), source: source)
        #expect(_Drag.current?.session === first)
        // 550 right of the first window's edge is 50 into the second.
        move(w, 550, 50)
        release(w, 550, 50)
        #expect(log.contains("there perform") && t.got != nil)
    }

    /// Another application's files come as one `text/uri-list`: each is an
    /// item, as on the pasteboard.
    @Test func anothersFilesAreReadAsFiles() throws {
        let (w, _) = scene()
        var asked: [String] = []
        let drag = try #require(_Drag.entered(types: ["public.file-url"], allowing: .copy) { type in
            asked.append(type)
            return Data("file:///tmp/a\r\n# no\r\nfile:///tmp/b%20c\r\n".utf8)
        })
        defer { drag.systemLeft() }
        #expect(asked.isEmpty, "nothing is read until it is asked for")
        let pasteboard = drag.draggingPasteboard
        #expect(pasteboard.types == [.fileURL] && drag.draggingSource == nil)
        #expect(pasteboard.string(forType: .fileURL) == "file:///tmp/a")
        let files = pasteboard.readObjects(forClasses: [NSURL.self], options: nil) as? [URL]
        #expect(files?.map(\.path) == ["/tmp/a", "/tmp/b c"])
        #expect(pasteboard.pasteboardItems?.count == 2)
        withExtendedLifetime(w) {}
    }

    /// Each drag from elsewhere has a number of its own and its own files,
    /// even one after another: a destination may keep what it read by the
    /// number.
    @Test func twoDragsFromElsewhereAreTwoDrags() throws {
        _ = scene()
        var seen: [(Int, [String])] = []
        for name in ["one", "two"] {
            let drag = try #require(_Drag.entered(types: ["public.file-url"], allowing: .copy) { _ in
                Data("file:///tmp/\(name)\r\n".utf8)
            })
            let files = drag.draggingPasteboard.readObjects(forClasses: [NSURL.self], options: nil) as? [URL]
            seen.append((drag.draggingSequenceNumber, files?.map(\.path) ?? []))
            drag.systemLeft()
        }
        #expect(seen[0].0 != seen[1].0)
        #expect(seen.map(\.1) == [["/tmp/one"], ["/tmp/two"]])
    }

    /// And nothing is left of it for the drag after.
    @Test func anOwnDragAfterAnothersHasItsOwnData() throws {
        let (w, _) = scene()
        let other = try #require(_Drag.entered(types: ["public.utf8-plain-text"], allowing: .copy) { _ in
            Data("theirs".utf8)
        })
        #expect(other.draggingPasteboard.string(forType: .string) == "theirs")
        other.systemLeft()
        let t = target("t", NSRect(x: 100, y: 0, width: 100, height: 100), in: w.contentView!)
        begin(w)
        move(w, 150, 50)
        release(w, 150, 50)
        #expect(t.got == "hello")
    }

    // Fable's drag review: each failed before its fix.

    /// What another application did is only what it was let do: a source
    /// told `.move` deletes its own.
    @Test func aSourceHearsOnlyWhatOthersWereAllowed() throws {
        for (outside, said, heard) in [([], NSDragOperation.move, 0), (.copy, .move, 0), (.copy, .copy, 1)]
        as [(NSDragOperation, NSDragOperation, UInt)] {
            let (w, source) = scene()
            var carried: _CarriedDrag?
            (NSApp._backend as! OffscreenBackendProvider).carriesDrags = { carried = $0; return true }
            source.mask = [.copy, .move]
            source.outside = outside
            begin(w)
            try #require(carried).ended(said)
            #expect(log.last == "ended \(heard)", "outside \(outside.rawValue), told \(said.rawValue)")
            #expect(_Drag.current == nil)
        }
    }

    @Test func aSecondDragLeavesTheFirstsDataAlone() {
        let (w, source) = scene()
        begin(w)
        let asked = source.askedForMask
        source.text = "second"
        _ = source.beginDraggingSession(with: [NSDraggingItem(pasteboardWriter: "x" as NSString)],
                                        event: mouse(.leftMouseDragged, .zero, in: w), source: source)
        #expect(NSPasteboard(name: .drag).string(forType: .string) == "hello")
        #expect(source.askedForMask == asked)
        release(w, 20, 10)
        #expect(_Drag.current == nil)
    }

    @Test func aPressAfterALostReleaseIsAnOrdinaryOne() {
        let (w, _) = scene()
        begin(w)
        log = []
        click(NSPoint(x: 10, y: 10), in: w)
        #expect(_Drag.current == nil && log == ["ended 0", "source mouseUp"])
    }

    /// As on a Mac, `NSWindow` isn't a destination itself: a subclass says
    /// it is, and writes the methods with no `override`.
    @Test func aWindowSubclassMayBeADestination() {
        final class DropWindow: NSWindow, NSDraggingDestination {
            func draggingEntered(_ sender: any NSDraggingInfo) -> NSDragOperation { .copy }
            func performDragOperation(_ sender: any NSDraggingInfo) -> Bool { log.append("subclass"); return true }
        }
        let (w, _) = scene()
        let other = DropWindow(contentRect: NSRect(x: 600, y: 100, width: 200, height: 200), styleMask: [.titled],
                               backing: .buffered, defer: false)
        other.registerForDraggedTypes([.string])
        other.orderFront(nil)
        held.append(other)
        begin(w)
        move(w, 550, 50)
        release(w, 550, 50)
        #expect(log.contains("subclass"))
    }

    /// `.generic` is a common answer; another application's copy allows it.
    @Test func anothersCopyAllowsAGenericAnswer() throws {
        let (w, _) = scene()
        let t = target("t", NSRect(x: 100, y: 0, width: 100, height: 100), in: w.contentView!)
        t.answer = .generic
        let drag = try #require(_Drag.entered(types: ["public.utf8-plain-text"],
                                              allowing: WaylandDragging.operations(.copy)) { _ in Data("g".utf8) })
        #expect(drag.systemMoved(to: w, at: NSPoint(x: 150, y: 50)) == .generic)
        #expect(drag.systemDropped() == .generic)
        #expect(t.got == "g")
    }

    @Test func aReleaseInNoWindowStillEndsTheDrag() {
        let (w, _) = scene()
        begin(w)
        NSApp.sendEvent(NSEvent.mouseEvent(with: .leftMouseUp, location: .zero, modifierFlags: [], timestamp: 0,
                                           windowNumber: 0, context: nil, eventNumber: 0, clickCount: 1, pressure: 0)!)
        #expect(_Drag.current == nil && log.last == "ended 0")
    }

    @Test func aWindowPassesADragToItsDelegate() {
        let (w, _) = scene()
        final class Delegate: NSObject, NSWindowDelegate, NSDraggingDestination {
            func draggingEntered(_ sender: any NSDraggingInfo) -> NSDragOperation {
                log.append("window entered \(sender.draggingDestinationWindow != nil)")
                return .copy
            }
            func performDragOperation(_ sender: any NSDraggingInfo) -> Bool { log.append("window perform"); return true }
        }
        let delegate = Delegate()
        held.append(delegate)
        w.delegate = delegate
        w.registerForDraggedTypes([.string])
        begin(w)
        move(w, 200, 150)
        // What `draggingEntered` answered stands, with no `draggingUpdated`.
        move(w, 210, 150)
        release(w, 210, 150)
        #expect(log.filter { $0 != "begins" } == ["window entered true", "window perform", "ended 1"])
        w.delegate = nil
    }

    @Test func aViewInTheToolbarCanTakeADrop() {
        let (w, _) = scene()
        @MainActor final class Bar: NSObject, NSToolbarDelegate {
            let view = DropView(frame: NSRect(x: 0, y: 0, width: 100, height: 24))
            let id = NSToolbarItem.Identifier("well")
            func toolbarDefaultItemIdentifiers(_ toolbar: NSToolbar) -> [NSToolbarItem.Identifier] { [id] }
            func toolbar(_ toolbar: NSToolbar, itemForItemIdentifier identifier: NSToolbarItem.Identifier,
                         willBeInsertedIntoToolbar flag: Bool) -> NSToolbarItem? {
                let item = NSToolbarItem(itemIdentifier: identifier)
                item.view = view
                return item
            }
        }
        let delegate = Bar()
        delegate.view.name = "well"
        delegate.view.registerForDraggedTypes([.string])
        let bar = NSToolbar(identifier: "drops")
        bar.delegate = delegate
        w.toolbar = bar
        held += [delegate, bar]
        begin(w)
        let at = delegate.view.convert(NSPoint(x: 50, y: 12), to: nil)
        move(w, at.x, at.y)
        release(w, at.x, at.y)
        #expect(log.contains("well perform"))
    }
}
