// SPDX-License-Identifier: BSD-2-Clause
//
// UndoManager: groups, redo, names, limits and notifications, with no run loop
// and no window. Each test is a few microseconds.

import Testing
import Foundation
@_spi(Otorongo) import OtoUndo

/// A document whose one edit is "set the text", undone by setting it back.
private final class Doc {
    var text = ""
    let um: UndoManager
    init(_ um: UndoManager) { self.um = um }
    func set(_ t: String, name: String? = nil) {
        let old = text
        um.registerUndo(withTarget: self) { $0.set(old) }
        if let name { um.setActionName(name) }
        text = t
    }
}

private final class Log: @unchecked Sendable {
    var names: [String] = []
    private var tokens: [any NSObjectProtocol] = []
    init(_ um: UndoManager) {
        for n: Notification.Name in [.NSUndoManagerCheckpoint, .NSUndoManagerWillUndoChange, .NSUndoManagerDidUndoChange,
                                     .NSUndoManagerWillRedoChange, .NSUndoManagerDidRedoChange,
                                     .NSUndoManagerDidOpenUndoGroup, .NSUndoManagerWillCloseUndoGroup,
                                     .NSUndoManagerDidCloseUndoGroup] {
            tokens.append(NotificationCenter.default.addObserver(forName: n, object: um, queue: nil) { [self] _ in
                names.append(n.rawValue.replacingOccurrences(of: "NSUndoManager", with: "").replacingOccurrences(of: "Notification", with: ""))
            })
        }
    }
    deinit { for t in tokens { NotificationCenter.default.removeObserver(t) } }
}

@Suite struct UndoManagerTests {
    @Test func undoAndRedoOneChange() {
        let um = UndoManager(); let d = Doc(um)
        d.set("one")
        #expect(um.canUndo && !um.canRedo)
        um.undo()
        #expect(d.text == "" && !um.canUndo && um.canRedo)
        um.redo()
        #expect(d.text == "one" && um.canUndo && !um.canRedo)
        um.undo()
        #expect(d.text == "")
    }

    @Test func aChangeMadeThisEventCanBeUndoneAtOnce() {
        let um = UndoManager(); let d = Doc(um)
        #expect(!um.canUndo)
        d.set("a")
        #expect(um.canUndo, "an action in the implicit group counts before the event ends")
        #expect(um.groupingLevel == 1)
        um.undo()
        #expect(d.text == "" && um.groupingLevel == 0)
    }

    @Test func theEventHookSplitsChangesIntoGroups() {
        let um = UndoManager(); let d = Doc(um)
        d.set("a"); d.set("ab")
        um.closeEventGroup()
        d.set("abc")
        um.closeEventGroup()
        #expect(um.groupingLevel == 0)
        um.undo()
        #expect(d.text == "ab", "the last event's change alone")
        um.undo()
        #expect(d.text == "", "the first event's two changes together, last first")
        um.redo()
        #expect(d.text == "ab")
    }

    @Test func theEventHookLeavesAnExplicitGroupAlone() {
        let um = UndoManager(); let d = Doc(um)
        um.beginUndoGrouping()
        d.set("a")
        um.closeEventGroup()
        #expect(um.groupingLevel == 1)
        um.endUndoGrouping()
        #expect(um.groupingLevel == 0 && um.canUndo)
    }

    @Test func explicitGroupsWithEventGroupingOff() {
        let um = UndoManager(); um.groupsByEvent = false; let d = Doc(um)
        um.beginUndoGrouping(); d.set("one"); um.endUndoGrouping()
        um.beginUndoGrouping(); d.set("two"); d.set("three"); um.endUndoGrouping()
        um.undo()
        #expect(d.text == "one")
        um.undo()
        #expect(d.text == "")
        #expect(!um.canUndo)
    }

    @Test func aNestedGroupMergesIntoItsParent() {
        let um = UndoManager(); um.groupsByEvent = false; let d = Doc(um)
        um.beginUndoGrouping()
        d.set("a")
        um.beginUndoGrouping(); d.set("b"); um.endUndoGrouping()
        #expect(um.groupingLevel == 1)
        um.endUndoGrouping()
        um.undo()
        #expect(d.text == "", "one Undo takes back both")
        #expect(!um.canUndo)
        um.redo()
        #expect(d.text == "b")
    }

    @Test func aNewChangeClearsRedo() {
        let um = UndoManager(); let d = Doc(um)
        d.set("a"); um.undo()
        #expect(um.canRedo)
        d.set("b")
        #expect(!um.canRedo)
    }

    @Test func undoingAndRedoingAreTrueInsideTheHandler() {
        let um = UndoManager()
        final class Probe { var seen: [String] = [] }
        let p = Probe()
        um.registerUndo(withTarget: p) { p in
            p.seen.append(um.isUndoing ? "undoing" : "?")
            um.registerUndo(withTarget: p) { p in p.seen.append(um.isRedoing ? "redoing" : "?") }
        }
        um.undo(); um.redo()
        #expect(p.seen == ["undoing", "redoing"])
        #expect(!um.isUndoing && !um.isRedoing)
    }

    @Test func actionNamesCarryAndMakeMenuTitles() {
        let um = UndoManager(); let d = Doc(um)
        #expect(um.undoMenuItemTitle == "Undo" && um.redoMenuItemTitle == "Redo")
        d.set("a", name: "Typing")
        #expect(um.undoActionName == "Typing" && um.undoMenuItemTitle == "Undo Typing")
        um.undo()
        #expect(um.undoActionName == "" && um.redoActionName == "Typing" && um.redoMenuItemTitle == "Redo Typing")
        um.redo()
        #expect(um.undoActionName == "Typing")
        #expect(um.undoMenuTitle(forUndoActionName: "Paste") == "Undo Paste")
    }

    @Test func aHandlerMayRenameTheRedo() {
        let um = UndoManager()
        final class T {}
        let t = T()
        um.registerUndo(withTarget: t) { _ in
            um.registerUndo(withTarget: t) { _ in }
            um.setActionName("Restore")
        }
        um.setActionName("Delete")
        um.undo()
        #expect(um.redoActionName == "Restore")
    }

    @Test func discardableFlagFollowsTheGroup() {
        let um = UndoManager(); let d = Doc(um)
        d.set("a"); um.setActionIsDiscardable(true)
        #expect(um.undoActionIsDiscardable)
        um.undo()
        #expect(um.redoActionIsDiscardable && !um.undoActionIsDiscardable)
    }

    @Test func levelsOfUndoDropTheOldest() {
        let um = UndoManager(); um.levelsOfUndo = 2; let d = Doc(um)
        for t in ["a", "b", "c"] { d.set(t); um.closeEventGroup() }
        um.undo(); um.undo()
        #expect(d.text == "a" && !um.canUndo)
        let u2 = UndoManager(); let e = Doc(u2)
        for t in ["a", "b", "c"] { e.set(t); u2.closeEventGroup() }
        u2.levelsOfUndo = 1
        u2.undo()
        #expect(e.text == "b" && !u2.canUndo, "lowering the limit trims at once")
    }

    @Test func disabledRegistrationRecordsNothing() {
        let um = UndoManager(); let d = Doc(um)
        um.disableUndoRegistration(); um.disableUndoRegistration()
        d.set("hidden")
        um.enableUndoRegistration()
        #expect(!um.isUndoRegistrationEnabled)
        d.set("still hidden")
        um.enableUndoRegistration()
        #expect(um.isUndoRegistrationEnabled && !um.canUndo)
        d.set("seen")
        #expect(um.canUndo)
    }

    @Test func removingActionsForATargetOrAll() {
        let um = UndoManager(); let a = Doc(um), b = Doc(um)
        a.set("a1"); um.closeEventGroup()
        b.set("b1"); um.closeEventGroup()
        um.removeAllActions(withTarget: a)
        um.undo()
        #expect(b.text == "" && a.text == "a1")
        #expect(!um.canUndo, "a's group went with it")
        b.set("b2"); um.removeAllActions()
        #expect(!um.canUndo && !um.canRedo && um.groupingLevel == 0)
    }

    @Test func aGoneTargetIsDropped() {
        let um = UndoManager()
        var d: Doc? = Doc(um)
        d?.set("x")
        #expect(um.canUndo)
        d = nil
        #expect(!um.canUndo, "nothing left that can be undone")
        um.undo()
    }

    @Test func notificationsComeInApplesOrder() {
        let um = UndoManager(); let d = Doc(um); let log = Log(um)
        d.set("a")
        um.closeEventGroup()
        #expect(log.names == ["Checkpoint", "DidOpenUndoGroup", "Checkpoint", "WillCloseUndoGroup", "DidCloseUndoGroup"])
        log.names = []
        um.undo()
        #expect(log.names == ["Checkpoint", "WillUndoChange", "DidUndoChange"])
        log.names = []
        um.redo()
        #expect(log.names == ["Checkpoint", "WillRedoChange", "DidRedoChange"])
    }

    @Test func manyStepsUndoInReverseAndRedoForward() {
        let um = UndoManager(); let d = Doc(um)
        for t in ["h", "he", "hel", "hell", "hello"] { d.set(t); um.closeEventGroup() }
        var seen: [String] = []
        while um.canUndo { um.undo(); seen.append(d.text) }
        #expect(seen == ["hell", "hel", "he", "h", ""])
        seen = []
        while um.canRedo { um.redo(); seen.append(d.text) }
        #expect(seen == ["h", "he", "hel", "hell", "hello"])
    }

    @Test func sizeAndSpeed() {
        let um = UndoManager(); let d = Doc(um)
        for i in 0..<2000 { d.set("\(i)"); um.closeEventGroup() }
        var n = 0
        while um.canUndo { um.undo(); n += 1 }
        #expect(n == 2000 && d.text == "")
    }
}
