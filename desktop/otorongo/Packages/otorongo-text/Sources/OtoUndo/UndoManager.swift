// SPDX-License-Identifier: BSD-2-Clause
//
// UndoManager (PHASE5 T1; spike P5.0a). The toolchain's Foundation has none,
// so this one is Otorongo's. Spelling and behaviour follow Apple's public
// documentation of NSUndoManager; nothing of Apple's or GNUstep's source was
// read (ADR-0002).
//
// What it keeps: a stack of undo groups and a stack of redo groups. An action
// is a closure that puts one change back and, while it runs, registers its own
// inverse (that is how redo comes to exist). A group is what one Undo undoes.
//
// **No run loop.** Apple's manager closes its implicit group "at the end of
// the event loop" through the run loop. Here the application calls
// `closeEventGroup()` once per event (AppKit's run loop does); the Foundation
// run loop is never touched, so nothing here spins on FreeBSD.
//
// Deviations from Apple's, all deliberate and listed:
//  - A nested group, when it closes, merges into its parent. `undoNestedGroup()`
//    therefore undoes the top group of the stack and needs no open group.
//  - `prepare(withInvocationTarget:)` (needs invocation forwarding) and
//    `registerUndo(withTarget:selector:object:)` are not built.
//  - Misuse Apple answers with an exception (an unbalanced end, undo with an
//    explicit group open, registering outside a group with `groupsByEvent`
//    off) stops with a precondition failure.
//  - Menu titles are English only.
//  - A target is held weakly; an action whose target is gone is dropped.

import Foundation

extension Notification.Name {
    public static let NSUndoManagerCheckpoint = Notification.Name("NSUndoManagerCheckpointNotification")
    public static let NSUndoManagerWillUndoChange = Notification.Name("NSUndoManagerWillUndoChangeNotification")
    public static let NSUndoManagerWillRedoChange = Notification.Name("NSUndoManagerWillRedoChangeNotification")
    public static let NSUndoManagerDidUndoChange = Notification.Name("NSUndoManagerDidUndoChangeNotification")
    public static let NSUndoManagerDidRedoChange = Notification.Name("NSUndoManagerDidRedoChangeNotification")
    public static let NSUndoManagerDidOpenUndoGroup = Notification.Name("NSUndoManagerDidOpenUndoGroupNotification")
    public static let NSUndoManagerWillCloseUndoGroup = Notification.Name("NSUndoManagerWillCloseUndoGroupNotification")
    public static let NSUndoManagerDidCloseUndoGroup = Notification.Name("NSUndoManagerDidCloseUndoGroupNotification")
}

private final class UndoAction {
    weak var target: AnyObject?
    let run: (AnyObject) -> Void
    init(target: AnyObject, run: @escaping (AnyObject) -> Void) { self.target = target; self.run = run }
    var isLive: Bool { target != nil }
}

private struct UndoGroup {
    var actions: [UndoAction] = []
    var name = ""
    var discardable = false
    mutating func prune() { actions.removeAll { !$0.isLive } }
}

#if OTO_OBJC
@objc(NSUndoManager) @objcMembers
#endif
open class UndoManager: NSObject {
    private var undoStack: [UndoGroup] = []
    private var redoStack: [UndoGroup] = []
    /// Open groups, outermost first. The first may be implicit (`groupsByEvent`).
    private var open: [UndoGroup] = []
    private var implicitOpen = false
    /// The group being filled by the inverse registrations of a running undo or redo.
    private var inverse: UndoGroup?
    private var disabled = 0
    private var _levels = 0
    private var _isUndoing = false
    private var _isRedoing = false

    public override init() { super.init() }

    // MARK: Configuration

    /// Whether a group opens by itself at the first registration and closes
    /// when the application calls `closeEventGroup()`. Default true.
    open var groupsByEvent = true

    /// The most groups kept; 0 (the default) is no limit. Lowering it drops the oldest.
    open var levelsOfUndo: Int {
        get { _levels }
        set { _levels = max(0, newValue); trim() }
    }

    // MARK: Registration

    /// Records how to undo the change just made. While an undo runs, the same
    /// call records how to redo it. `target` is held weakly.
    open func registerUndo<TargetType: AnyObject>(withTarget target: TargetType, handler: @escaping (TargetType) -> Void) {
        guard disabled == 0 else { return }
        let action = UndoAction(target: target) { handler($0 as! TargetType) }
        if _isUndoing || _isRedoing {
            inverse?.actions.append(action)
            return
        }
        if open.isEmpty {
            precondition(groupsByEvent, "UndoManager: registerUndo with no open group and groupsByEvent off")
            openGroup(implicit: true)
        }
        open[open.count - 1].actions.append(action)
        // A new change makes what was undone unreachable.
        redoStack.removeAll()
    }

    open var isUndoRegistrationEnabled: Bool { disabled == 0 }
    open func disableUndoRegistration() { disabled += 1 }
    open func enableUndoRegistration() {
        precondition(disabled > 0, "UndoManager: enableUndoRegistration without disableUndoRegistration")
        disabled -= 1
    }

    // MARK: Grouping

    open var groupingLevel: Int { open.count }

    open func beginUndoGrouping() { openGroup(implicit: false) }

    open func endUndoGrouping() {
        precondition(!open.isEmpty, "UndoManager: endUndoGrouping without beginUndoGrouping")
        closeGroup()
    }

    /// The application calls this at the end of each event: it closes the
    /// group `groupsByEvent` opened, if that is the only one open.
    @_spi(Otorongo) open func closeEventGroup() {
        if implicitOpen && open.count == 1 { closeGroup() }
    }

    private func openGroup(implicit: Bool) {
        post(.NSUndoManagerCheckpoint)
        if implicit && open.isEmpty { implicitOpen = true }
        open.append(UndoGroup())
        post(.NSUndoManagerDidOpenUndoGroup)
    }

    private func closeGroup() {
        post(.NSUndoManagerCheckpoint)
        post(.NSUndoManagerWillCloseUndoGroup)
        var g = open.removeLast()
        if open.isEmpty {
            implicitOpen = false
            g.prune()
            if !g.actions.isEmpty {
                undoStack.append(g)
                trim()
            }
        } else if !g.actions.isEmpty {
            // Merges into the parent, which keeps the first name given.
            if open[open.count - 1].name.isEmpty { open[open.count - 1].name = g.name }
            open[open.count - 1].actions.append(contentsOf: g.actions)
        }
        post(.NSUndoManagerDidCloseUndoGroup)
    }

    private func trim() {
        guard _levels > 0 else { return }
        if undoStack.count > _levels { undoStack.removeFirst(undoStack.count - _levels) }
        if redoStack.count > _levels { redoStack.removeFirst(redoStack.count - _levels) }
    }

    // MARK: Undo and redo

    open var isUndoing: Bool { _isUndoing }
    open var isRedoing: Bool { _isRedoing }

    open var canUndo: Bool {
        prune()
        return !undoStack.isEmpty || open.contains { !$0.actions.isEmpty }
    }

    open var canRedo: Bool {
        prune()
        return !redoStack.isEmpty
    }

    /// Undoes the last group. With `groupsByEvent`, an implicit group still
    /// open is closed first, so a change made in this event can be undone.
    open func undo() {
        if implicitOpen && open.count == 1 { closeGroup() }
        precondition(open.isEmpty, "UndoManager: undo with an open group")
        undoNestedGroup()
    }

    /// Undoes the top group of the stack. (Apple's can run inside an open
    /// group; this one needs none, and `undo()` is the same call.)
    open func undoNestedGroup() {
        precondition(open.isEmpty || implicitOpen, "UndoManager: undoNestedGroup inside an explicit group")
        if implicitOpen && open.count == 1 { closeGroup() }
        prune()
        guard let group = undoStack.popLast() else { return }
        post(.NSUndoManagerCheckpoint)
        post(.NSUndoManagerWillUndoChange)
        var made = UndoGroup(); made.name = group.name; made.discardable = group.discardable
        inverse = made
        _isUndoing = true
        for a in group.actions.reversed() { if let t = a.target { a.run(t) } }
        _isUndoing = false
        made = inverse ?? made
        inverse = nil
        made.prune()
        if !made.actions.isEmpty { redoStack.append(made); trim() }
        post(.NSUndoManagerDidUndoChange)
    }

    open func redo() {
        precondition(open.isEmpty || implicitOpen, "UndoManager: redo inside an explicit group")
        if implicitOpen && open.count == 1 { closeGroup() }
        prune()
        guard let group = redoStack.popLast() else { return }
        post(.NSUndoManagerCheckpoint)
        post(.NSUndoManagerWillRedoChange)
        var made = UndoGroup(); made.name = group.name; made.discardable = group.discardable
        inverse = made
        _isRedoing = true
        for a in group.actions.reversed() { if let t = a.target { a.run(t) } }
        _isRedoing = false
        made = inverse ?? made
        inverse = nil
        made.prune()
        if !made.actions.isEmpty { undoStack.append(made); trim() }
        post(.NSUndoManagerDidRedoChange)
    }

    // MARK: Removing

    /// Forgets everything: both stacks, any open group, and a disabled state.
    open func removeAllActions() {
        undoStack.removeAll(); redoStack.removeAll(); open.removeAll()
        implicitOpen = false; disabled = 0
    }

    open func removeAllActions(withTarget target: Any) {
        let t = target as AnyObject
        func strip(_ gs: inout [UndoGroup]) {
            for i in gs.indices { gs[i].actions.removeAll { $0.target === t } }
            gs.removeAll { $0.actions.isEmpty }
        }
        strip(&undoStack); strip(&redoStack)
        for i in open.indices { open[i].actions.removeAll { $0.target === t } }
    }

    /// Drops what can no longer run, from the top of each stack only: a dead
    /// target deeper down matters when its group is reached, and looking at
    /// every group on every query would make a long history quadratic.
    private func prune() {
        func top(_ gs: inout [UndoGroup]) {
            while !gs.isEmpty {
                gs[gs.count - 1].prune()
                if gs[gs.count - 1].actions.isEmpty { gs.removeLast() } else { break }
            }
        }
        top(&undoStack); top(&redoStack)
        for i in open.indices { open[i].prune() }
    }

    // MARK: Names and menu titles

    /// Names the group being built (the open one; while undoing, the redo group).
    /// With no group open, it has no effect.
    open func setActionName(_ actionName: String) {
        if let _ = inverse { inverse?.name = actionName }
        else if !open.isEmpty { open[0].name = actionName }
    }

    open func setActionIsDiscardable(_ discardable: Bool) {
        if inverse != nil { inverse?.discardable = discardable }
        else if !open.isEmpty { open[0].discardable = discardable }
    }

    open var undoActionName: String { canUndo ? (undoStack.last?.name ?? open.first?.name ?? "") : "" }
    open var redoActionName: String { canRedo ? (redoStack.last?.name ?? "") : "" }
    open var undoActionIsDiscardable: Bool { canUndo && (undoStack.last?.discardable ?? open.first?.discardable ?? false) }
    open var redoActionIsDiscardable: Bool { canRedo && (redoStack.last?.discardable ?? false) }

    open var undoMenuItemTitle: String { undoMenuTitle(forUndoActionName: undoActionName) }
    open var redoMenuItemTitle: String { redoMenuTitle(forUndoActionName: redoActionName) }
    open func undoMenuTitle(forUndoActionName actionName: String) -> String {
        actionName.isEmpty ? "Undo" : "Undo \(actionName)"
    }
    open func redoMenuTitle(forUndoActionName actionName: String) -> String {
        actionName.isEmpty ? "Redo" : "Redo \(actionName)"
    }

    private func post(_ name: Notification.Name) {
        NotificationCenter.default.post(name: name, object: self)
    }
}
