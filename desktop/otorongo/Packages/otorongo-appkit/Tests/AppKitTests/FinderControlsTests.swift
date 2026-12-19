// SPDX-License-Identifier: BSD-2-Clause
//
// What the Finder needed of AppKit (PHASE4 S5.6): image and cell views, the
// segmented control, the search field, file icons, the title bar's icon, a
// toolbar's measured widths, and rows dragged from tables and outlines.

import Foundation
import Testing
@_spi(Otorongo) import Appearance
@_spi(Otorongo) @testable import AppKit

#if canImport(Glibc)
import Glibc
#endif

@MainActor private var held: [AnyObject] = []

@Responder
private final class Receiver: NSObject {
    var sent: [String] = []
    @IBAction func chose(_ sender: Any?) {
        if let control = sender as? NSSegmentedControl { sent.append("segment \(control.selectedSegment)") }
        if let field = sender as? NSSearchField { sent.append("search \(field.stringValue)") }
    }
}

@MainActor private func shown(_ view: NSView, size: NSSize = NSSize(width: 300, height: 200)) -> NSWindow {
    _ = freshApp()
    let w = window(size)
    w.contentView!.addSubview(view)
    w.makeKeyAndOrderFront(nil)
    held += [w, view]
    return w
}

private func clickView(_ view: NSView, _ p: NSPoint, upAt: NSPoint? = nil) {
    MainActor.assumeIsolated {
        let w = view.window!
        view.mouseDown(with: mouse(.leftMouseDown, view.convert(p, to: nil), in: w))
        if let upAt { view.mouseDragged(with: mouse(.leftMouseDragged, view.convert(upAt, to: nil), in: w)) }
        view.mouseUp(with: mouse(.leftMouseUp, view.convert(upAt ?? p, to: nil), in: w))
    }
}

@MainActor @Suite(.serialized) struct ImageAndCellViewTests {
    @Test func aPictureIsCentredAndScaledAsSaid() {
        let view = NSImageView(frame: NSRect(x: 0, y: 0, width: 100, height: 40))
        view.image = NSImage(size: NSSize(width: 20, height: 10))
        #expect(view._imageRect == NSRect(x: 40, y: 15, width: 20, height: 10))
        view.imageScaling = .scaleProportionallyUpOrDown
        #expect(view._imageRect == NSRect(x: 10, y: 0, width: 80, height: 40))
        view.imageScaling = .scaleAxesIndependently
        #expect(view._imageRect == view.bounds)
        view.image = NSImage(size: NSSize(width: 200, height: 100))
        view.imageScaling = .scaleProportionallyDown
        #expect(view._imageRect == NSRect(x: 10, y: 0, width: 80, height: 40))
        view.imageScaling = .scaleNone
        #expect(view._imageRect.size == NSSize(width: 200, height: 100))
        view.image = nil
        #expect(view._imageRect == .zero)
    }

    @Test func aCellViewSaysItsRowsColourToItsText() {
        let cell = NSTableCellView(frame: NSRect(x: 0, y: 0, width: 100, height: 18))
        let text = NSTextField(labelWithString: "a")
        cell.addSubview(text)
        cell.textField = text
        #expect(cell.textField === text && cell.backgroundStyle == .normal)
        cell.backgroundStyle = .emphasized
        #expect(text.textCell?._shownTextColor == NSColor.white)
        cell.backgroundStyle = .normal
        #expect(text.textCell?._shownTextColor == NSColor.controlTextColor)
    }
}

@MainActor @Suite(.serialized) struct SegmentedControlTests {
    private func control(_ mode: NSSegmentedControl.SwitchTracking, _ receiver: Receiver) -> NSSegmentedControl {
        let c = NSSegmentedControl(labels: ["One", "Two", "Three"], trackingMode: mode, target: receiver,
                                   action: Selector("chose:"))
        for i in 0..<3 { c.setWidth(i == 1 ? 22 : 23, forSegment: i) }
        c.sizeToFit()
        return c
    }

    /// filemanager-2's view switch: 23, 22 and 23 with a point between.
    @Test func itsWidthIsItsSegmentsAndTheirDividers() {
        let c = control(.selectOne, Receiver())
        #expect(c.frame.size == NSSize(width: 70, height: 23))
        #expect(c._segment(at: NSPoint(x: 22, y: 10)) == 0 && c._segment(at: NSPoint(x: 24, y: 10)) == 1)
        #expect(c._segment(at: NSPoint(x: 69, y: 10)) == 2 && c._segment(at: NSPoint(x: 70, y: 10)) == nil)
        c.setWidth(0, forSegment: 0)
        c.sizeToFit()
        #expect(c.frame.width > 47 + 12)
    }

    @Test func aClickChoosesOneAndSends() {
        let receiver = Receiver()
        let c = control(.selectOne, receiver)
        _ = shown(c)
        #expect(c.selectedSegment == -1)
        clickView(c, NSPoint(x: 30, y: 10))
        clickView(c, NSPoint(x: 60, y: 10))
        #expect(receiver.sent == ["segment 1", "segment 2"])
        #expect(c.isSelected(forSegment: 2) && !c.isSelected(forSegment: 1))
        c.selectedSegment = 0
        #expect(c.isSelected(forSegment: 0) && !c.isSelected(forSegment: 2) && receiver.sent.count == 2)
        c.selectedSegment = -1
        #expect(c.selectedSegment == -1 && !c.isSelected(forSegment: 0))
    }

    @Test func aPressLetGoElsewhereOrOnADisabledSegmentDoesNothing() {
        let receiver = Receiver()
        let c = control(.selectOne, receiver)
        _ = shown(c)
        c.setEnabled(false, forSegment: 1)
        clickView(c, NSPoint(x: 30, y: 10))
        clickView(c, NSPoint(x: 10, y: 10), upAt: NSPoint(x: 60, y: 10))
        c.isEnabled = false
        clickView(c, NSPoint(x: 10, y: 10))
        #expect(receiver.sent.isEmpty && c.selectedSegment == -1)
    }

    @Test func anyAreToggledAndAMomentaryOneStaysUp() {
        let receiver = Receiver()
        let many = control(.selectAny, receiver)
        _ = shown(many)
        clickView(many, NSPoint(x: 10, y: 10))
        clickView(many, NSPoint(x: 60, y: 10))
        clickView(many, NSPoint(x: 10, y: 10))
        #expect(!many.isSelected(forSegment: 0) && many.isSelected(forSegment: 2))
        let button = control(.momentary, receiver)
        _ = shown(button)
        receiver.sent = []
        clickView(button, NSPoint(x: 30, y: 10))
        // The action hears which at the press, and -1 at the release (Apple's
        // page for `momentary`); nothing stays chosen.
        #expect(receiver.sent == ["segment 1", "segment -1"] && button.selectedSegment == -1
                && !button.isSelected(forSegment: 1) && button.indexOfSelectedItem == -1)
        // Let go elsewhere: the press's action is still ended.
        receiver.sent = []
        clickView(button, NSPoint(x: 30, y: 10), upAt: NSPoint(x: 500, y: 10))
        #expect(receiver.sent == ["segment 1", "segment -1"])
        // While it is held, it is the one selected.
        receiver.sent = []
        MainActor.assumeIsolated {
            let w = button.window!
            button.mouseDown(with: mouse(.leftMouseDown, button.convert(NSPoint(x: 30, y: 10), to: nil), in: w))
            #expect(button.selectedSegment == 1 && button.indexOfSelectedItem == 1 && receiver.sent == ["segment 1"])
            button.mouseUp(with: mouse(.leftMouseUp, button.convert(NSPoint(x: 30, y: 10), to: nil), in: w))
        }
        #expect(button.selectedSegment == -1)
        button.setSelected(true, forSegment: 1)
        #expect(!button.isSelected(forSegment: 1))
    }

    /// Apple's page for `momentary`: a continuous one also sends at repeating
    /// intervals until the release, then the final action.
    @Test func aHeldContinuousMomentaryOneRepeatsUntilTheRelease() {
        let receiver = Receiver()
        let c = control(.momentary, receiver)
        c.isContinuous = true
        c._repeatDelay = 0.001
        c._repeatInterval = 0.002
        let w = shown(c)
        let inside = c.convert(NSPoint(x: 30, y: 10), to: nil)
        c.mouseDown(with: mouse(.leftMouseDown, inside, in: w))
        #expect(c._isRepeating && receiver.sent == ["segment 1"])
        let end = Date(timeIntervalSinceNow: 0.2)
        while receiver.sent.count < 4, Date() < end {
            RunLoop.current.run(until: Date(timeIntervalSinceNow: 0.002))
        }
        #expect(receiver.sent.count >= 4 && receiver.sent.allSatisfy { $0 == "segment 1" })
        // Out of the segment it holds its tongue; back in, it goes on.
        c.mouseDragged(with: mouse(.leftMouseDragged, c.convert(NSPoint(x: 500, y: 10), to: nil), in: w))
        c._repeat()
        let quiet = receiver.sent.count
        c._repeat()
        #expect(receiver.sent.count == quiet)
        c.mouseDragged(with: mouse(.leftMouseDragged, inside, in: w))
        c._repeat()
        #expect(receiver.sent.count == quiet + 1)
        c.mouseUp(with: mouse(.leftMouseUp, inside, in: w))
        #expect(!c._isRepeating && receiver.sent.last == "segment -1" && c.selectedSegment == -1)
        let total = receiver.sent.count
        RunLoop.current.run(until: Date(timeIntervalSinceNow: 0.01))
        #expect(receiver.sent.count == total, "nothing is sent after the release")
    }

    @Test func theRepeatStopsWithWhatItServes() {
        let receiver = Receiver()
        let c = control(.momentary, receiver)
        c.isContinuous = true
        let w = shown(c)
        let at = c.convert(NSPoint(x: 30, y: 10), to: nil)
        func press() { c.mouseDown(with: mouse(.leftMouseDown, at, in: w)) }
        func release() { c.mouseUp(with: mouse(.leftMouseUp, at, in: w)) }
        // The window ordered out, the control hidden, or disabled.
        press(); w.orderOut(nil); c._repeat()
        #expect(!c._isRepeating)
        release(); w.makeKeyAndOrderFront(nil)
        press(); c.isHidden = true; c._repeat()
        #expect(!c._isRepeating)
        release(); c.isHidden = false
        press(); c.isEnabled = false; c._repeat()
        #expect(!c._isRepeating)
        release(); c.isEnabled = true
        // The control gone, its timer goes with it.
        c._repeatDelay = 0.001
        c._repeatInterval = 0.002
        var timer: Timer?
        var gone: NSSegmentedControl? = NSSegmentedControl(labels: ["a"], trackingMode: .momentary, target: receiver,
                                                          action: Selector("chose:"))
        gone?.setWidth(40, forSegment: 0)
        gone?.isContinuous = true
        gone?._repeatDelay = 0.001
        gone?._repeatInterval = 0.002
        let w2 = window()
        w2.contentView?.addSubview(gone!)
        w2.makeKeyAndOrderFront(nil)
        gone?.mouseDown(with: mouse(.leftMouseDown, gone!.convert(NSPoint(x: 10, y: 10), to: nil), in: w2))
        timer = gone?._repeatTimer
        #expect(timer?.isValid == true)
        gone?.removeFromSuperview()
        gone = nil
        // The timer goes at its next tick; wait for it, up to a bound, instead of a fixed 20 ms that a slow core misses.
        let limit = Date(timeIntervalSinceNow: 5)
        while timer?.isValid == true && Date() < limit { RunLoop.current.run(until: Date(timeIntervalSinceNow: 0.01)) }
        #expect(timer?.isValid == false)
    }

    @Test func aContinuousSelectingOneAndANonContinuousMomentaryOneDoNotRepeat() {
        let receiver = Receiver()
        let one = control(.selectOne, receiver)
        one.isContinuous = true
        let w = shown(one)
        one.mouseDown(with: mouse(.leftMouseDown, one.convert(NSPoint(x: 30, y: 10), to: nil), in: w))
        #expect(!one._isRepeating)
        one.mouseUp(with: mouse(.leftMouseUp, one.convert(NSPoint(x: 30, y: 10), to: nil), in: w))
        let momentary = control(.momentary, receiver)
        let w2 = shown(momentary)
        momentary.mouseDown(with: mouse(.leftMouseDown, momentary.convert(NSPoint(x: 30, y: 10), to: nil), in: w2))
        #expect(!momentary._isRepeating)
        momentary.mouseUp(with: mouse(.leftMouseUp, momentary.convert(NSPoint(x: 30, y: 10), to: nil), in: w2))
    }

    @Test func anIndexThatIsNoSegmentIsIgnored() {
        let c = control(.selectOne, Receiver())
        c.setLabel("x", forSegment: 9)
        c.setSelected(true, forSegment: -2)
        c.selectedSegment = 7
        #expect(c.label(forSegment: 9) == nil && c.width(forSegment: -1) == 0 && c.selectedSegment == -1)
        c.selectedSegment = 2
        c.segmentCount = 2
        #expect(c.selectedSegment == -1)
        c.segmentCount = -1
        #expect(c.segmentCount == 0)
    }
}

@MainActor @Suite(.serialized) struct SearchFieldTests {
    private func field(_ receiver: Receiver) -> (NSWindow, NSSearchField) {
        let field = NSSearchField(frame: NSRect(x: 10, y: 10, width: 120, height: 20))
        field.target = receiver
        field.action = Selector("chose:")
        let w = shown(field)
        _ = w.makeFirstResponder(field)
        return (w, field)
    }

    private func type(_ text: String, in w: NSWindow) { for ch in text { NSApp.sendEvent(key(String(ch), in: w)) } }

    @Test func atOnceItSendsAtEachChange() {
        let receiver = Receiver()
        let (w, field) = field(receiver)
        field.sendsSearchStringImmediately = true
        type("ab", in: w)
        #expect(receiver.sent == ["search a", "search ab"])
    }

    @Test func otherwiseItSendsOnceAfterAPause() {
        let receiver = Receiver()
        let (w, field) = field(receiver)
        type("abc", in: w)
        #expect(receiver.sent.isEmpty)
        field._sendWaiting()
        field._sendWaiting()
        #expect(receiver.sent == ["search abc"])
    }

    /// The pause is a real one, and leaving the field doesn't lose the
    /// search.
    @Test func nothingIsSentBeforeThePauseAndLeavingSendsWhatWaited() {
        let receiver = Receiver()
        let (w, field) = field(receiver)
        type("ab", in: w)
        for _ in 0..<5 { _ = RunLoop.current.run(mode: .default, before: Date().addingTimeInterval(0.001)) }
        #expect(receiver.sent.isEmpty)
        _ = w.makeFirstResponder(nil)
        #expect(receiver.sent == ["search ab"])
        _ = w.makeFirstResponder(field)
        type("c", in: w)
        _ = field.abortEditing()
        field._sendWaiting()
        #expect(receiver.sent == ["search ab"])
    }

    @Test func theWholeStringIsSentOnReturnAlone() {
        let receiver = Receiver()
        let (w, field) = field(receiver)
        field.sendsWholeSearchString = true
        type("ab", in: w)
        field._sendWaiting()
        #expect(receiver.sent.isEmpty)
        type("\r", in: w)
        #expect(receiver.sent == ["search ab"])
    }
}

@MainActor @Suite(.serialized) struct FileIconTests {
    private func folder() throws -> String {
        let root = NSTemporaryDirectory() + "oto-icons-\(getpid())-\(UInt32.random(in: 0..<UInt32.max))"
        try FileManager.default.createDirectory(atPath: root + "/Folder", withIntermediateDirectories: true)
        for name in ["Some.app", "Some.bundle"] {
            try FileManager.default.createDirectory(atPath: root + "/" + name, withIntermediateDirectories: false)
        }
        try Data().write(to: URL(fileURLWithPath: root + "/plain"))
        return root
    }

    /// By what is there, with nothing opened: a pipe would never answer.
    @Test func packagesAndKindsAreToldFromTheStatusAlone() throws {
        let root = try folder()
        defer { try? FileManager.default.removeItem(atPath: root) }
        #expect(mkfifo(root + "/pipe", 0o600) == 0)
        let workspace = NSWorkspace.shared
        for (name, package) in [("Folder", false), ("Some.app", true), ("Some.bundle", true), ("plain", false),
                                ("pipe", false), ("missing.app", false)] {
            #expect(workspace.isFilePackage(atPath: root + "/" + name) == package, "\(name)")
            let icon = workspace.icon(forFile: root + "/" + name)
            #expect(icon.isValid && icon.size == NSSize(width: 32, height: 32), "\(name)")
        }
    }

    /// What the window asked to have looked up, and answered by the test.
    private final class Lookups {
        var pending: [(path: String, deliver: @MainActor @Sendable (String) -> Void)] = []
        let saved = NSWindow._lookUpIconName
        init() { NSWindow._lookUpIconName = { [unowned self] path, deliver in pending.append((path, deliver)) } }
        deinit { NSWindow._lookUpIconName = saved }

        /// The answer a file system gives for the request at `index`.
        @MainActor func answer(_ index: Int) {
            let request = pending[index]
            request.deliver(NSWorkspace.shared._iconName(forFile: request.path))
        }
    }

    /// Setting the URL doesn't ask the file system on the thread that sets
    /// it; the icon comes with the answer.
    @Test func settingTheURLAsksNothingOnThisThread() {
        _ = freshApp()
        let w = window(NSSize(width: 615, height: 300))
        let lookups = Lookups()
        let before = NSWorkspace._kindLookups
        w.representedURL = URL(fileURLWithPath: "/")
        #expect(NSWorkspace._kindLookups == before)
        #expect(lookups.pending.map(\.path) == ["/"] && w._titleIcon == nil)
        lookups.answer(0)
        #expect(w._titleIcon != nil && NSWorkspace._kindLookups == before + 1)
        // A URL that isn't a file has nothing to ask.
        w.representedURL = URL(string: "https://example.org/")
        #expect(lookups.pending.count == 1 && w._titleIcon == nil)
    }

    /// One asking is out at a time for a window; what is set meanwhile is
    /// asked when it answers, for the latest only; the old icon stands
    /// between (no blanking); an answer overtaken by an icon set from outside
    /// is not used.
    @Test func oneAskingIsOutAtATimeAndTheLatestIsWhatIsAskedNext() {
        _ = freshApp()
        let w = window(NSSize(width: 615, height: 300))
        let lookups = Lookups()
        w.representedURL = URL(fileURLWithPath: "/tmp/")
        w.representedURL = URL(fileURLWithPath: "/usr")
        w.representedURL = URL(fileURLWithPath: "/")
        #expect(lookups.pending.map(\.path) == ["/tmp"], "a hung file system costs one thread, not three")
        lookups.answer(0)
        #expect(w._titleIcon == nil, "that answer is for a URL that has gone")
        #expect(lookups.pending.map(\.path) == ["/tmp", "/"], "the latest is asked, not the one between")
        lookups.answer(1)
        let first = w._titleIcon
        #expect(first != nil)
        // Another file: the icon isn't blanked while it is asked.
        w.representedURL = URL(fileURLWithPath: "/etc")
        #expect(w._titleIcon === first && lookups.pending.count == 3)
        lookups.answer(2)
        #expect(w._titleIcon != nil && w._titleIcon !== first)
        // Unset while out, and its answer coming late.
        w.representedURL = URL(fileURLWithPath: "/usr")
        w.representedURL = nil
        #expect(w._titleIcon == nil)
        lookups.answer(3)
        #expect(w._titleIcon == nil)
        // Set from outside since the asking.
        w.representedURL = URL(fileURLWithPath: "/etc")
        let mine = NSImage(size: NSSize(width: 16, height: 16))
        w._titleIcon = mine
        lookups.answer(4)
        #expect(w._titleIcon === mine)
    }

    /// The page for `representedURL`: set the URL, then the button's image.
    /// The button is there at once, though the file's icon is on its way,
    /// and the program's picture sticks past the late answer, even when a
    /// second URL's asking was waiting behind the first.
    @Test func aCustomIconSetRightAfterTheURLSticks() {
        _ = freshApp()
        let w = window(NSSize(width: 300, height: 200))
        let lookups = Lookups()
        w.representedURL = URL(fileURLWithPath: "/tmp/")
        w.representedURL = URL(fileURLWithPath: "/")
        let button = w.standardWindowButton(.documentIconButton)
        #expect(button != nil, "a file is represented: the button is there before its icon")
        let mine = NSImage(size: NSSize(width: 16, height: 16))
        button?.image = mine
        #expect(w._titleIcon === mine)
        lookups.answer(0)
        #expect(lookups.pending.count == 2)
        lookups.answer(1)
        #expect(w._titleIcon === mine, "the answers for the files don't replace it")
        // Hidden by the program, the frame doesn't draw it either.
        #expect(w._frameKey.titleIcon)
        button?.isHidden = true
        #expect(!w._frameKey.titleIcon)
    }

    /// Apple's page for `standardWindowButton`: nil when the button is not in
    /// the window's hierarchy, which for the picture before the title is when
    /// there is none; its image customises the icon (the page for
    /// `representedURL`).
    @Test func theDocumentIconButtonIsTheTitlesPictureWhileThereIsOne() {
        _ = freshApp()
        let w = window(NSSize(width: 300, height: 200))
        #expect(w.standardWindowButton(.documentIconButton) == nil, "no picture, no button")
        w._titleIcon = NSImage(size: NSSize(width: 16, height: 16))
        let button = w.standardWindowButton(.documentIconButton)
        #expect(button != nil && button === w.standardWindowButton(.documentIconButton) && button?.isHidden == false)
        // Known difference: the lights are the frame's, so they answer nil.
        #expect(w.standardWindowButton(.closeButton) == nil && w.standardWindowButton(.zoomButton) == nil)
        let picture = NSImage(size: NSSize(width: 16, height: 16))
        button?.image = picture
        #expect(w._titleIcon === picture && button?.image === picture)
        button?.isHidden = true
        #expect(button?.isHidden == true, "a program may hide it")
        button?.isHidden = false
        w._titleIcon = nil
        #expect(button?.image == nil && button?.isHidden == true && w.standardWindowButton(.documentIconButton) == nil)
        let borderless = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 50, height: 50), styleMask: [],
                                  backing: .buffered, defer: false)
        borderless._titleIcon = NSImage(size: NSSize(width: 16, height: 16))
        #expect(borderless.standardWindowButton(.documentIconButton) == nil)
    }

    @Test func aWindowShowsItsFilesIconBeforeItsTitle() {
        _ = freshApp()
        let w = window(NSSize(width: 615, height: 300))
        w.title = "Applications"
        let before = FrameArt.titleLayout(w.title, width: 615)
        #expect(w._titleIcon == nil && !w._frameKey.titleIcon)
        let lookups = Lookups()
        w.representedURL = URL(fileURLWithPath: "/")
        lookups.answer(0)
        #expect(w._titleIcon != nil && w.representedFilename == "/")
        let key = w._frameKey
        let icon = FrameArt.titleIconRect(key, width: 615)!
        let text = FrameArt.titleLayout(w.title, width: 615, leading: 19)
        let width = FrameArt.titleLayout(w.title, width: 615).centerX
        // The icon and title are centred together: the title moves right by
        // half the room the icon takes, and the icon stands 3 before it.
        #expect(width == before.centerX && abs(text.centerX - before.centerX - 9.5) < 0.01)
        #expect(icon.size == CGSize(width: 16, height: 16) && icon.minY == 3 && icon.maxX < text.centerX)
        w.representedFilename = ""
        #expect(w.representedURL == nil && w._titleIcon == nil)
        w.representedURL = URL(string: "https://example.org/")
        #expect(w._titleIcon == nil)
    }
}

// MARK: - Rows dragged

/// A drag begins on the run loop's next turn.
@MainActor private func turn() {
    for _ in 0..<3 { _ = RunLoop.current.run(mode: .default, before: Date().addingTimeInterval(0.001)) }
}

@MainActor private final class Files: NSTableViewDataSource {
    var rows: [String]
    var writes = true
    var answer: NSDragOperation = .move
    var retarget: (Int, NSTableView.DropOperation)?
    var log: [String] = []
    init(_ rows: [String]) { self.rows = rows }

    func numberOfRows(in tableView: NSTableView) -> Int { rows.count }
    func tableView(_ tableView: NSTableView, pasteboardWriterForRow row: Int) -> (any NSPasteboardWriting)? {
        writes ? rows[row] as NSString : nil
    }
    func tableView(_ tableView: NSTableView, draggingSession session: NSDraggingSession,
                   willBeginAt screenPoint: NSPoint, forRowIndexes rowIndexes: IndexSet) {
        log.append("begins \(rowIndexes.map(String.init).joined(separator: ","))")
    }
    func tableView(_ tableView: NSTableView, draggingSession session: NSDraggingSession,
                   endedAt screenPoint: NSPoint, operation: NSDragOperation) {
        log.append("ended \(operation.rawValue)")
    }
    func tableView(_ tableView: NSTableView, validateDrop info: any NSDraggingInfo, proposedRow row: Int,
                   proposedDropOperation dropOperation: NSTableView.DropOperation) -> NSDragOperation {
        let line = "propose \(row) \(dropOperation == .on ? "on" : "above")"
        if log.last != line { log.append(line) }
        if let retarget { tableView.setDropRow(retarget.0, dropOperation: retarget.1) }
        return answer
    }
    func tableView(_ tableView: NSTableView, acceptDrop info: any NSDraggingInfo, row: Int,
                   dropOperation: NSTableView.DropOperation) -> Bool {
        let items = info.draggingPasteboard.pasteboardItems?.compactMap { $0.string(forType: .string) } ?? []
        log.append("accept \(row) \(dropOperation == .on ? "on" : "above") \(items.joined(separator: "+"))")
        return true
    }
}

@MainActor private func list(_ source: Files, in w: NSWindow, x: CGFloat, outline: Bool = false) -> NSTableView {
    let t = outline ? NSOutlineView(frame: .zero) : NSTableView(frame: .zero)
    let c = NSTableColumn(identifier: NSUserInterfaceItemIdentifier("name"))
    c.width = 97
    t.addTableColumn(c)
    t.headerView = nil
    t.allowsMultipleSelection = true
    t.dataSource = source
    t.registerForDraggedTypes([.string])
    let scroll = NSScrollView(frame: NSRect(x: x, y: 0, width: 100, height: 100))
    scroll.documentView = t
    w.contentView!.addSubview(scroll)
    held += [t, source, scroll]
    return t
}

/// The window point at `y` down `table`'s first rows (pitch 18).
@MainActor private func at(_ table: NSTableView, _ y: CGFloat) -> NSPoint { table.convert(NSPoint(x: 20, y: y), to: nil) }

@MainActor private func send(_ type: NSEvent.EventType, _ p: NSPoint, in w: NSWindow) {
    NSApp.sendEvent(mouse(type, p, in: w))
}

@MainActor @Suite(.serialized) struct RowDraggingTests {
    init() { _Drag.current?.end([]) }

    private func two() -> (NSWindow, Files, NSTableView, Files, NSTableView) {
        _ = freshApp()
        let w = window(NSSize(width: 300, height: 200))
        w.makeKeyAndOrderFront(nil)
        held.append(w)
        let left = Files(["a", "b", "c"]), right = Files(["x", "y", "z"])
        return (w, left, list(left, in: w, x: 0), right, list(right, in: w, x: 150))
    }

    @Test func aRowDraggedOntoAnotherTableIsProposedAndAccepted() {
        let (w, left, from, right, to) = two()
        send(.leftMouseDown, at(from, 27), in: w)
        send(.leftMouseDragged, at(from, 29), in: w)
        #expect(_Drag.current == nil, "not far enough yet")
        send(.leftMouseDragged, at(from, 40), in: w)
        turn()
        #expect(_Drag.current != nil && left.log == ["begins 1"])
        // The middle of a row is on it; its edges are between rows.
        for y: CGFloat in [27, 20, 34, 70] { send(.leftMouseDragged, at(to, y), in: w) }
        #expect(right.log == ["propose 1 on", "propose 1 above", "propose 2 above", "propose 3 above"])
        send(.leftMouseUp, at(to, 70), in: w)
        #expect(right.log.last == "accept 3 above b" && left.log.last == "ended \(NSDragOperation.move.rawValue)")
        #expect(to._drop == nil && from._draggedRows.isEmpty)
    }

    @Test func theDataSourceMayAimTheDropElsewhereOrRefuseIt() {
        let (w, left, from, right, to) = two()
        right.retarget = (-1, .on)
        send(.leftMouseDown, at(from, 9), in: w)
        send(.leftMouseDragged, at(from, 30), in: w)
        send(.leftMouseDragged, at(to, 27), in: w)
        #expect(to._drop == _TableDrop(row: -1, operation: .on))
        send(.leftMouseUp, at(to, 27), in: w)
        #expect(right.log.last == "accept -1 on a")
        right.log = []
        left.log = []
        right.retarget = nil
        right.answer = []
        send(.leftMouseDown, at(from, 9), in: w)
        send(.leftMouseDragged, at(from, 30), in: w)
        send(.leftMouseDragged, at(to, 27), in: w)
        #expect(to._drop == nil)
        send(.leftMouseUp, at(to, 27), in: w)
        #expect(right.log == ["propose 1 on"] && left.log.last == "ended 0")
    }

    /// No mark for an operation the source doesn't allow, though the data
    /// source named it.
    @Test func aDropIsMarkedOnlyForWhatTheSourceAllows() {
        let (w, _, from, right, to) = two()
        from.setDraggingSourceOperationMask(.copy, forLocal: true)
        right.answer = .move
        send(.leftMouseDown, at(from, 9), in: w)
        send(.leftMouseDragged, at(from, 30), in: w)
        send(.leftMouseDragged, at(to, 27), in: w)
        #expect(to._drop == nil, "the source allows no move")
        right.answer = [.move, .copy]
        send(.leftMouseDragged, at(to, 28), in: w)
        #expect(to._drop == _TableDrop(row: 1, operation: .on))
        send(.leftMouseUp, at(to, 28), in: w)
        #expect(right.log.last == "accept 1 on a")
    }

    /// Apple's page: on a row is -1 (the table) to the last, above a row 0 to
    /// the count; others leave the proposal.
    @Test func setDropRowTakesOnlyWhatApplesPageAllows() {
        let (w, _, from, right, to) = two()
        send(.leftMouseDown, at(from, 9), in: w)
        send(.leftMouseDragged, at(from, 30), in: w)
        let cases: [((Int, NSTableView.DropOperation), _TableDrop)] = [
            ((2, .on), _TableDrop(row: 2, operation: .on)),
            ((3, .above), _TableDrop(row: 3, operation: .above)),
            ((-1, .on), _TableDrop(row: -1, operation: .on)),
            ((0, .above), _TableDrop(row: 0, operation: .above)),
            ((3, .on), _TableDrop(row: 1, operation: .on)),
            ((4, .above), _TableDrop(row: 1, operation: .on)),
            ((-1, .above), _TableDrop(row: 1, operation: .on)),
            ((-5, .on), _TableDrop(row: 1, operation: .on)),
        ]
        for (retarget, shown) in cases {
            right.retarget = retarget
            send(.leftMouseDragged, at(to, 27), in: w)
            send(.leftMouseDragged, at(to, 28), in: w)
            #expect(to._drop == shown, "\(retarget)")
        }
        send(.leftMouseUp, at(to, 28), in: w)
    }

    @Test func severalSelectedRowsAreDraggedTogetherAndAClickAloneKeepsOne() {
        let (w, left, from, right, to) = two()
        from.selectRowIndexes(IndexSet([0, 2]), byExtendingSelection: false)
        send(.leftMouseDown, at(from, 45), in: w)
        #expect(from.selectedRowIndexes == IndexSet([0, 2]), "kept while it may be a drag")
        send(.leftMouseDragged, at(from, 60), in: w)
        turn()
        send(.leftMouseDragged, at(to, 27), in: w)
        send(.leftMouseUp, at(to, 27), in: w)
        #expect(left.log.first == "begins 0,2" && right.log.last == "accept 1 on a+c")
        #expect(from.selectedRowIndexes == IndexSet([0, 2]))
        send(.leftMouseDown, at(from, 45), in: w)
        send(.leftMouseUp, at(from, 45), in: w)
        #expect(from.selectedRowIndexes == IndexSet(integer: 2))
    }

    @Test func aPressOnOneOfSeveralWithNothingToDragIsAPressThere() {
        let (w, left, from, _, _) = two()
        left.writes = false
        from.selectRowIndexes(IndexSet([0, 2]), byExtendingSelection: false)
        send(.leftMouseDown, at(from, 45), in: w)
        send(.leftMouseDragged, at(from, 50), in: w)
        send(.leftMouseUp, at(from, 50), in: w)
        #expect(from.selectedRowIndexes == IndexSet(integer: 2))
    }

    /// A reload during a press, or under a drag, leaves nothing aimed at
    /// rows that have gone.
    @Test func aReloadDuringAPressOrADragForgetsTheOldRows() {
        let (w, left, from, right, to) = two()
        from.selectRowIndexes(IndexSet([1, 2]), byExtendingSelection: false)
        send(.leftMouseDown, at(from, 45), in: w)
        left.rows = ["a"]
        from.reloadData()
        send(.leftMouseUp, at(from, 45), in: w)
        #expect(from.selectedRowIndexes.allSatisfy { $0 < 1 } && from.selectedRow < 1)
        send(.leftMouseDown, at(from, 9), in: w)
        send(.leftMouseDragged, at(from, 30), in: w)
        send(.leftMouseDragged, at(to, 40), in: w)
        #expect(to._drop != nil)
        right.rows = []
        to.reloadData()
        #expect(to._drop == nil)
        // The release asks again, of the table as it now is.
        send(.leftMouseUp, at(to, 40), in: w)
        #expect(right.log.last == "accept 0 above a", "\(right.log)")
    }

    @Test func aSubclassSaysWhatItsDragsMayDo() {
        final class Gives: NSTableView {
            override func draggingSession(_ session: NSDraggingSession,
                                          sourceOperationMaskFor context: NSDraggingContext) -> NSDragOperation { .link }
        }
        let table: any NSDraggingSource = Gives(frame: .zero)
        let session = _Drag.begin(items: [], source: table, at: .zero, from: nil)
        #expect(table.draggingSession(session, sourceOperationMaskFor: .outsideApplication) == .link)
        _Drag.current?.end([])
    }

    @Test func rowsWithNothingToWriteAreSelectedByDraggingAsBefore() {
        let (w, left, from, _, _) = two()
        left.writes = false
        send(.leftMouseDown, at(from, 9), in: w)
        send(.leftMouseDragged, at(from, 45), in: w)
        send(.leftMouseUp, at(from, 45), in: w)
        #expect(_Drag.current == nil && from.selectedRowIndexes == IndexSet(integersIn: 0...2) && left.log.isEmpty)
    }
}

@MainActor private final class Tree: NSOutlineViewDataSource {
    var log: [String] = []
    var retarget: (String?, Int)?
    var retargetRow: (Int, NSTableView.DropOperation)?
    var answer: NSDragOperation = .copy
    let children: [String: [String]] = ["": ["folder", "file"], "folder": ["inner", "other"]]

    func outlineView(_ outlineView: NSOutlineView, numberOfChildrenOfItem item: Any?) -> Int {
        children[item as? String ?? ""]?.count ?? 0
    }
    func outlineView(_ outlineView: NSOutlineView, child index: Int, ofItem item: Any?) -> Any {
        children[item as? String ?? ""]![index]
    }
    func outlineView(_ outlineView: NSOutlineView, isItemExpandable item: Any) -> Bool {
        item as? String == "folder"
    }
    func outlineView(_ outlineView: NSOutlineView, pasteboardWriterForItem item: Any) -> (any NSPasteboardWriting)? {
        item as! String as NSString
    }
    func outlineView(_ outlineView: NSOutlineView, draggingSession session: NSDraggingSession,
                     willBeginAt screenPoint: NSPoint, forItems draggedItems: [Any]) {
        log.append("begins \(draggedItems.map { "\($0)" }.joined(separator: ","))")
    }
    func outlineView(_ outlineView: NSOutlineView, validateDrop info: any NSDraggingInfo, proposedItem item: Any?,
                     proposedChildIndex index: Int) -> NSDragOperation {
        let line = "propose \(item as? String ?? "root") \(index)"
        if log.last != line { log.append(line) }
        if let retarget { outlineView.setDropItem(retarget.0, dropChildIndex: retarget.1) }
        if let retargetRow { outlineView.setDropRow(retargetRow.0, dropOperation: retargetRow.1) }
        return answer
    }
    func outlineView(_ outlineView: NSOutlineView, acceptDrop info: any NSDraggingInfo, item: Any?,
                     childIndex index: Int) -> Bool {
        log.append("accept \(item as? String ?? "root") \(index)")
        return true
    }
}

@MainActor @Suite(.serialized) struct OutlineDraggingTests {
    init() { _Drag.current?.end([]) }

    private func outline() -> (NSWindow, Tree, NSOutlineView) {
        _ = freshApp()
        let w = window(NSSize(width: 300, height: 200))
        w.makeKeyAndOrderFront(nil)
        let tree = Tree()
        let view = NSOutlineView(frame: .zero)
        let c = NSTableColumn(identifier: NSUserInterfaceItemIdentifier("name"))
        c.width = 200
        view.addTableColumn(c)
        view.headerView = nil
        view.dataSource = tree
        view.registerForDraggedTypes([.string])
        let scroll = NSScrollView(frame: NSRect(x: 0, y: 0, width: 220, height: 150))
        scroll.documentView = view
        w.contentView!.addSubview(scroll)
        held += [w, tree, view, scroll]
        view.expandItem("folder")
        return (w, tree, view)
    }

    /// Rows: folder, inner, other, file.
    @Test func aPlaceInAnOutlineIsAnItemAndAChildOfIt() {
        let (w, tree, view) = outline()
        send(.leftMouseDown, view.convert(NSPoint(x: 150, y: 63), to: nil), in: w)
        send(.leftMouseDragged, view.convert(NSPoint(x: 150, y: 80), to: nil), in: w)
        turn()
        for y: CGFloat in [9, 38, 56, 110] { send(.leftMouseDragged, view.convert(NSPoint(x: 150, y: y), to: nil), in: w) }
        #expect(tree.log == ["begins file", "propose folder -1", "propose folder 1", "propose root 1",
                             "propose root 2"], "\(tree.log)")
        send(.leftMouseUp, view.convert(NSPoint(x: 150, y: 110), to: nil), in: w)
        #expect(tree.log.last == "accept root 2")
    }

    @Test func aRetargetedDropIsShownAndAcceptedWhereItWasAimed() {
        let (w, tree, view) = outline()
        tree.retarget = ("folder", 2)
        send(.leftMouseDown, view.convert(NSPoint(x: 150, y: 63), to: nil), in: w)
        send(.leftMouseDragged, view.convert(NSPoint(x: 150, y: 80), to: nil), in: w)
        send(.leftMouseDragged, view.convert(NSPoint(x: 150, y: 9), to: nil), in: w)
        // After the folder's last row, which is above "file".
        #expect(view._drop == _TableDrop(row: 3, operation: .above))
        send(.leftMouseUp, view.convert(NSPoint(x: 150, y: 9), to: nil), in: w)
        #expect(tree.log.last == "accept folder 2")
    }

    private func dragOver(_ w: NSWindow, _ view: NSOutlineView, at y: CGFloat) {
        send(.leftMouseDown, view.convert(NSPoint(x: 150, y: 63), to: nil), in: w)
        send(.leftMouseDragged, view.convert(NSPoint(x: 150, y: 80), to: nil), in: w)
        send(.leftMouseDragged, view.convert(NSPoint(x: 150, y: y), to: nil), in: w)
    }

    /// Apple's page: the default is regular; none shows nothing.
    @Test func theFeedbackStyleDefaultsToRegularAndNoneHidesTheMark() {
        let (_, _, view) = outline()
        #expect(view.draggingDestinationFeedbackStyle == .regular)
        func marked() -> Bool {
            let image = drawn(300, 120, flipped: true) { view._drawDrop($0) }
            return (0..<120).contains { y in (0..<300).contains { x in image.at(x, y).a != 0 } }
        }
        view._drop = _TableDrop(row: 1, operation: .above)
        #expect(marked())
        view._drop = _TableDrop(row: 1, operation: .on)
        for style in [NSTableView.DraggingDestinationFeedbackStyle.regular, .sourceList, .gap] {
            view.draggingDestinationFeedbackStyle = style
            #expect(marked(), "\(style)")
        }
        view.draggingDestinationFeedbackStyle = .none
        #expect(!marked() && view._drop != nil, "the drop is still aimed")
    }

    /// The mark is for an operation the source allows.
    @Test func aDropIsMarkedOnlyForWhatTheSourceAllows() {
        let (w, tree, view) = outline()
        view.setDraggingSourceOperationMask(.move, forLocal: true)
        tree.answer = .copy
        dragOver(w, view, at: 9)
        #expect(view._drop == nil, "the source allows no copy")
        tree.answer = [.copy, .move]
        send(.leftMouseDragged, view.convert(NSPoint(x: 150, y: 10), to: nil), in: w)
        #expect(view._drop != nil)
        send(.leftMouseUp, view.convert(NSPoint(x: 150, y: 10), to: nil), in: w)
    }

    /// `setDropRow` is honoured by an outline too, within what Apple's page
    /// allows; `setDropItem` likewise.
    @Test func anOutlineHonoursSetDropRowAndTakesOnlyItemsItHas() {
        let (w, tree, view) = outline()
        // Rows: folder, inner, other, file. On the second row: an item, on.
        tree.retargetRow = (1, .on)
        dragOver(w, view, at: 9)
        #expect(view._drop == _TableDrop(row: 1, operation: .on) && tree.log.contains("propose folder -1"))
        send(.leftMouseUp, view.convert(NSPoint(x: 150, y: 9), to: nil), in: w)
        #expect(tree.log.last == "accept inner -1")
        // Above the last row's end: after the last row, in the root.
        tree.retargetRow = (4, .above)
        dragOver(w, view, at: 9)
        #expect(view._drop == _TableDrop(row: 4, operation: .above))
        send(.leftMouseUp, view.convert(NSPoint(x: 150, y: 9), to: nil), in: w)
        #expect(tree.log.last == "accept root 2")
        // The whole outline.
        tree.retargetRow = (-1, .on)
        dragOver(w, view, at: 9)
        #expect(view._drop == _TableDrop(row: -1, operation: .on))
        send(.leftMouseUp, view.convert(NSPoint(x: 150, y: 9), to: nil), in: w)
        #expect(tree.log.last == "accept root -1")
        // Rows that aren't there, and "above" -1, leave the proposal.
        for bad: (Int, NSTableView.DropOperation) in [(9, .on), (5, .above), (-1, .above), (-2, .on), (4, .on)] {
            tree.retargetRow = bad
            dragOver(w, view, at: 9)
            #expect(view._drop == _TableDrop(row: 0, operation: .on), "\(bad)")
            send(.leftMouseUp, view.convert(NSPoint(x: 150, y: 9), to: nil), in: w)
        }
        // An item that isn't in the outline, or a child past the last.
        tree.retargetRow = nil
        for bad: (String?, Int) in [("nothing", 0), ("folder", 3), ("folder", -2), ("file", 1)] {
            tree.retarget = bad
            dragOver(w, view, at: 9)
            #expect(view._drop == _TableDrop(row: 0, operation: .on), "\(bad)")
            send(.leftMouseUp, view.convert(NSPoint(x: 150, y: 9), to: nil), in: w)
        }
        tree.retarget = ("folder", 2)
        dragOver(w, view, at: 9)
        #expect(view._drop == _TableDrop(row: 3, operation: .above))
        send(.leftMouseUp, view.convert(NSPoint(x: 150, y: 9), to: nil), in: w)
    }
}
