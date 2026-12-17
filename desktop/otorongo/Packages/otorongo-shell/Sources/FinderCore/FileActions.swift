// SPDX-License-Identifier: BSD-2-Clause
//
// What the person does to files (PHASE4 S5.6), from the menus, from a
// dragged file's drop and from a name typed over: all of it comes through
// here, and is done by FileOperations and Trash.
//
// What has no folder of its own to change in is left alone: a disk, and a
// port among the applications, whose entry is the system's.

import Foundation
@_spi(Otorongo) import AppKit

/// What a drop would do with what is dragged.
package enum DropAction: Equatable, Sendable {
    case move, copy, trash

    package var operation: NSDragOperation {
        switch self {
        case .move: .move
        case .copy: .copy
        case .trash: .move
        }
    }
}

extension Entry {
    /// The file this is, if it is one that may be moved, renamed or thrown
    /// away.
    package var changeable: FilePath? {
        guard let item, item.title == nil else { return nil }
        return item.path
    }
}

extension FinderApp {
    // MARK: What is acted on

    /// The window or desktop last pressed in, which the file commands act on.
    package var selectedEntries: [Entry] {
        if desktopIsTarget { return desktop?.selectedEntries ?? [] }
        return front?.selectedEntries ?? []
    }

    package var selectedFiles: [FilePath] { selectedEntries.compactMap(\.changeable) }

    var isEditingName: Bool {
        desktop?.nameEditor != nil
            || browsers.contains { $0.iconView.nameEditor != nil || $0.listView.nameEditor != nil }
    }

    /// Where a new folder goes: the folder in front, else the desktop. Nil in
    /// the computer's window and the Trash.
    package var targetFolder: FilePath? {
        guard !desktopIsTarget, let front else { return system.places.desktop }
        guard case .folder(let path) = front.place, path != system.places.trash, !system.trashSeen.holds(path) else {
            return nil
        }
        return path
    }

    // MARK: Doing

    /// Do `work` off the thread, then show what changed and say what went
    /// wrong.
    private func act(on paths: [FilePath], _ work: @escaping @Sendable () -> FileResult,
                     then done: (@MainActor (FileResult) -> Void)? = nil) {
        system.perform(on: paths, work) { [weak self] result in
            guard let self else { return }
            self.reloadAll()
            done?(result)
            if let problem = result.problem {
                self.trace("problem \(problem)")
                self.tell(problem)
            } else {
                self.trace("done")
            }
        }
    }

    /// A new folder, selected and ready to be named.
    package func makeFolder() {
        guard let folder = targetFolder else { return }
        let onDesktop = desktopIsTarget || front == nil
        let window = front
        act(on: [folder], { FileResult.of { () throws(FileError) in [try FileOperations.makeFolder(in: folder)] } }) {
            [weak self] result in
            guard let self, let made = result.made.first else { return }
            // When it has been read again, which may be after a disk's wait.
            if onDesktop {
                self.whenDesktopShown {
                    self.desktop?.select(files: [made])
                    self.desktop?.rename(made)
                }
            } else {
                window?.whenShown {
                    window?.select(files: [made])
                    window?.rename(made)
                }
            }
        }
    }

    package func duplicateSelection() {
        let files = selectedFiles.filter { !system.trashSeen.holds($0) }
        guard !files.isEmpty else { return }
        // What is made is in the folder: that is claimed too.
        act(on: files + files.compactMap(\.parent)) {
            FileResult.each(files) { (file) throws(FileError) in try FileOperations.duplicate(file) }
        }
    }

    package func trashSelection() { trash(selectedFiles) }

    package func trash(_ files: [FilePath]) {
        let trash = system.trash
        // What was seen to be there already; the putting looks again.
        let files = files.filter { !system.trashSeen.holds($0) }
        guard !files.isEmpty else { return }
        act(on: files) { FileResult.each(files) { (file) throws(FileError) in try trash.put(file) } }
    }

    /// Give `file` the name typed.
    package func rename(_ file: FilePath, to name: String) {
        guard name != String(decoding: file.name, as: UTF8.self), !name.isEmpty else { return }
        // An application is shown without its ".app", and keeps it.
        let full = knownItem(at: file)?.kind == .application && !name.hasSuffix(".app") ? name + ".app" : name
        guard Array(full.utf8) != file.name else { return }
        let onDesktop = desktopIsTarget
        let window = front
        act(on: [file] + (file.parent.map { [$0] } ?? []),
            { FileResult.of { () throws(FileError) in [try FileOperations.rename(file, to: full)] } }) {
            result in
            guard let renamed = result.made.first else { return }
            if onDesktop {
                self.whenDesktopShown { self.desktop?.select(files: [renamed]) }
            } else {
                window?.whenShown { window?.select(files: [renamed]) }
            }
        }
    }

    // MARK: Dragged files

    /// What dropping `files` onto the folder `folder` would do, given what
    /// whoever drags them `allowed`; nil for nothing. Where they may only be
    /// copied (as another application may say), they are never moved.
    package func dropAction(_ files: [FilePath], onto folder: FilePath,
                            allowing allowed: NSDragOperation = .every) -> DropAction? {
        guard let action = wantedAction(files, onto: folder) else { return nil }
        // Not `.generic`: another application's copy-only drag says that too.
        let mayMove = !allowed.isDisjoint(with: [.move, .delete])
        switch action {
        case .trash: return mayMove ? .trash : nil
        case .move:
            if mayMove { return .move }
            return allowed.contains(.copy) ? .copy : nil
        case .copy: return allowed.isDisjoint(with: [.copy, .generic]) ? nil : .copy
        }
    }

    private func wantedAction(_ files: [FilePath], onto folder: FilePath) -> DropAction? {
        guard !files.isEmpty else { return nil }
        let trashed = system.trashSeen.folders
        func inTrash(_ path: FilePath) -> Bool { trashed.contains { path.isWithin($0) } }
        // Not into itself, and not where they all are.
        if files.contains(where: { folder.isWithin($0) }) { return nil }
        if folder == system.places.trash {
            return files.contains(where: inTrash) ? nil : .trash
        }
        if files.allSatisfy({ $0.parent == folder }) { return nil }
        // Into a folder that is in the Trash is not how things are thrown
        // away.
        if inTrash(folder) { return nil }
        // On one volume a drag moves; between two it copies. The volumes are
        // known from what was read; what wasn't is asked for, and the drag is
        // refused until it is answered: never guessed.
        var there = knownDevice(of: folder, following: true)
        var own = files.map { ($0, knownDevice(of: $0, following: false)) }
        if there == nil || own.contains(where: { $0.1 == nil }) {
            learnDevices(of: (there == nil ? [(folder, true)] : []) + own.filter { $0.1 == nil }.map { ($0.0, false) })
            // Answered on the spot where nothing waits for a disk.
            there = knownDevice(of: folder, following: true)
            own = files.map { ($0, knownDevice(of: $0, following: false)) }
        }
        guard let there, own.allSatisfy({ $0.1 != nil }) else { return nil }
        return own.allSatisfy { $0.1 == there } ? .move : .copy
    }

    // MARK: What is known without asking a disk

    /// What is at `path`, if a window or the desktop shows it.
    package func knownItem(at path: FilePath) -> FileItem? {
        for browser in browsers {
            if let item = browser.content.entries.lazy.compactMap(\.item).first(where: { $0.path == path })
                ?? browser.cachedItem(at: path) {
                return item
            }
        }
        return desktop?.entries.lazy.compactMap(\.item).first { $0.path == path }
    }

    /// The volume of `path`, from what was read of it, or of a folder that
    /// shows it.
    private func knownDevice(of path: FilePath, following: Bool) -> UInt64? {
        if let item = knownItem(at: path) { return following ? item.followedDevice : item.device }
        if following {
            if path == system.places.desktop, let device = desktopDevice { return device }
            for browser in browsers where browser.place == .folder(path) {
                if let device = browser.folderDevice { return device }
            }
        }
        // Learnt, and kept only a while: a disk may be mounted on it since.
        guard let known = devices[Device(path: path, following: following)],
              Date().timeIntervalSince(known.at) < Self.deviceKept else { return nil }
        return known.device
    }

    /// How long what was asked of a disk is believed: seconds.
    static let deviceKept: TimeInterval = 10

    /// Believe none of what was learnt of the volumes.
    package func forgetDevices() { devices = [:] }

    package struct Device: Hashable {
        var path: FilePath
        var following: Bool
    }

    private func learnDevices(of wanted: [(FilePath, Bool)]) {
        for (path, following) in wanted {
            let key = Device(path: path, following: following)
            guard askingDevices.insert(key).inserted else { continue }
            system.lookUpDevice(of: path, following: following) { [weak self] device in
                self?.askingDevices.remove(key)
                // An answer of none is not kept: it is asked again.
                if let device { self?.devices[key] = (device, Date()) }
            }
        }
    }

    @discardableResult
    package func drop(_ files: [FilePath], onto folder: FilePath, at place: IconPlace? = nil,
                      on surface: IconSurface = .window, allowing allowed: NSDragOperation = .every) -> Bool {
        guard let action = dropAction(files, onto: folder, allowing: allowed) else { return false }
        switch action {
        case .trash:
            trash(files)
        case .move:
            let bin = system.trash
            act(on: files + [folder], { FileResult.each(files) { (file) throws(FileError) in
                let moved = try FileOperations.move(file, into: folder)
                // Taken out of the Trash, it is nothing the Trash tells of.
                bin.forget(movedFrom: file)
                return moved
            } }, then: landed(at: place, on: surface))
        case .copy:
            act(on: files + [folder],
                { FileResult.each(files) { (file) throws(FileError) in try FileOperations.copy(file, into: folder) } },
                then: landed(at: place, on: surface))
        }
        return true
    }

    /// Put what arrived where it was let go.
    private func landed(at place: IconPlace?, on surface: IconSurface) -> (@MainActor (FileResult) -> Void)? {
        guard let place else { return nil }
        return { [weak self] result in
            guard let self, result.made.count == 1 else { return }
            self.place([(result.made[0], place)], on: surface)
        }
    }

    /// Remember where icons were put, and show them there.
    package func place(_ places: [(FilePath, IconPlace)], on surface: IconSurface) {
        system.setIconPlaces(places, on: surface) { [weak self] refused in
            guard let self else { return }
            if refused > 0 { self.trace("\(refused) places not kept") }
            self.reloadAll()
            self.trace("placed \(places.map { String(decoding: $0.0.name, as: UTF8.self) }.joined(separator: ", "))")
        }
    }

    // MARK: The Trash

    /// Ask, then delete what is in the Trash.
    package func askToEmptyTrash() {
        guard !system.trashSeen.isEmpty else { trace("empty the Trash: nothing seen in it"); return }
        trace("empty the Trash: asking")
        ask(Self.question, detail: Self.warning, confirm: "OK") { [weak self] in self?.emptyTrash() }
    }

    private static let question = "Are you sure you want to remove the items in the Trash permanently?"
    private static let warning = "You cannot undo this action."

    /// The question's content, drawn (oto-finderscene).
    package static func emptyTrashQuestion() -> Data? {
        let alert = FinderAlert(question, detail: warning, confirmed: {}) { _ in }
        alert.show()
        alert.panel.display()
        return (alert.panel._backend as? OffscreenWindowBackend)?.image?.pngData()
    }

    /// Delete what is in the Trash, each volume's by itself: one that hangs
    /// holds up only its own.
    package func emptyTrash() {
        trace("empty the Trash: confirmed")
        emptyTrash(items: system.trashSeen.contents)
    }

    /// Delete these of what is in the Trash, each trash's by itself: nothing
    /// put there since the question was answered, and one volume that hangs
    /// holds up only its own. One notice for all that went wrong.
    package func emptyTrash(items: [FilePath]) {
        let trash = system.trash
        var byFolder: [FilePath: [FilePath]] = [:]
        for item in items { if let folder = item.parent { byFolder[folder, default: []].append(item) } }
        let order = byFolder.keys.sorted { $0.bytes.lexicographicallyPrecedes($1.bytes) }
        let told = Told(order.count)
        for folder in order {
            let these = byFolder[folder] ?? []
            system.perform(on: [folder], {
                FileResult(made: [], problem: trash.empty(filesFolder: folder, only: these).first?.description)
            }) { [weak self] result in
                guard let self else { return }
                self.reloadAll()
                told.problem = told.problem ?? result.problem
                told.remaining -= 1
                if told.remaining == 0 {
                    if let problem = told.problem {
                        self.trace("problem \(problem)")
                        self.tell(problem)
                    } else {
                        self.trace("done")
                    }
                }
            }
        }
    }

    /// What is left to hear of, and the first thing that went wrong.
    private final class Told {
        var remaining: Int
        var problem: String?
        init(_ remaining: Int) { self.remaining = remaining }
    }
}

/// What an operation made, and the first thing that went wrong.
package struct FileResult: Sendable, Equatable {
    package var made: [FilePath]
    package var problem: String?

    package init(made: [FilePath], problem: String?) {
        self.made = made
        self.problem = problem
    }

    static func of(_ work: () throws(FileError) -> [FilePath]) -> FileResult {
        do throws(FileError) {
            return FileResult(made: try work(), problem: nil)
        } catch {
            return FileResult(made: [], problem: error.description)
        }
    }

    /// Each in turn: one that fails doesn't stop the rest.
    static func each(_ files: [FilePath], _ work: (FilePath) throws(FileError) -> FilePath) -> FileResult {
        var result = FileResult(made: [], problem: nil)
        for file in files {
            do throws(FileError) {
                result.made.append(try work(file))
            } catch {
                if result.problem == nil { result.problem = error.description }
            }
        }
        return result
    }
}
