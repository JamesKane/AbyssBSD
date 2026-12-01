// SPDX-License-Identifier: BSD-2-Clause
//
// The Trash and file work, a volume at a time (PHASE4 S5.6): a volume that
// hangs leaves what is on the others to be seen and done.

import Foundation
import Testing
@_spi(Otorongo) import AppKit
@testable import FinderCore

@MainActor private func spin(until done: () -> Bool, seconds: Double = 2) -> Bool {
    let until = Date(timeIntervalSinceNow: seconds)
    while !done(), Date() < until { RunLoop.current.run(until: Date(timeIntervalSinceNow: 0.005)) }
    return done()
}

private final class Gate: @unchecked Sendable {
    private let lock = NSLock()
    private var semaphore = DispatchSemaphore(value: 0)
    private var entered = 0
    var enteredCount: Int { lock.withLock { entered } }
    func wait() {
        lock.withLock { entered += 1 }
        semaphore.wait()
    }
    func open() { for _ in 0..<16 { semaphore.signal() } }
}

private final class Log: @unchecked Sendable {
    private let lock = NSLock()
    private var lines: [String] = []
    func add(_ line: String) { lock.withLock { lines.append(line) } }
    var all: [String] { lock.withLock { lines } }
}

@MainActor @Suite(.serialized) struct TrashVolumeTests {
    @MainActor private struct Setup {
        let box = Folder()
        let a: FilePath, b: FilePath
        let system: LocalSystem
        let gate = Gate()

        init() {
            let app = NSApplication.shared
            app._backend = OffscreenBackendProvider()
            let home = box.directory("home")
            a = box.directory("volA")
            b = box.directory("volB")
            let uid = getuid()
            for (name, thing) in [("volA", "one"), ("volB", "two")] {
                box.directory("\(name)/.Trash-\(uid)/files")
                box.directory("\(name)/.Trash-\(uid)/info")
                box.file("\(name)/.Trash-\(uid)/files/\(thing)")
            }
            box.directory("home/trash/files")
            box.file("home/trash/files/mine")
            let volumes = [a, b]
            let trash = Trash(home: home.appending("trash")!, user: home, volumes: { volumes })
            system = LocalSystem(places: Places(home: home, userName: "Kim"), trash: trash)
            let gate = gate, a = a
            system.lookAtVolume = { trash, top in
                if top == a { gate.wait() }
                return trash.lookAtVolume(top)
            }
        }

        func leaves() -> Set<String> {
            Set(system.trashSeen.contents.map { String(decoding: $0.name, as: UTF8.self) })
        }
    }

    @Test func aVolumeThatHangsLeavesTheOthersTrashesSeen() throws {
        let s = Setup()
        defer { s.gate.open() }
        var changes = 0
        s.system.lookAtTrash { changes += 1 }
        #expect(spin { s.leaves() == ["mine", "two"] }, "\(s.leaves())")
        // Asked again while that one waits: no second look of it.
        s.system.lookAtTrash { changes += 1 }
        _ = spin(until: { false }, seconds: 0.1)
        #expect(s.gate.enteredCount == 1)
        s.gate.open()
        #expect(spin { s.leaves() == ["mine", "one", "two"] })
        #expect(changes >= 2)
    }

    /// Work that waits keeps back only work that touches what it does (and
    /// what must wait for everything), and begins in the order asked.
    @Test func workThatHangsKeepsBackOnlyWorkThatTouchesWhatItDoes() throws {
        let s = Setup()
        let log = Log()
        let held = Gate()
        func work(_ name: String, wait: Gate? = nil) -> @Sendable () -> FileResult {
            { wait?.wait(); log.add(name); return FileResult(made: [], problem: nil) }
        }
        var told: [String] = []
        let a = s.a.appending("x")!, inA = s.a.appending("x")!.appending("deep")!, b = s.b.appending("x")!
        let home = s.box.directory("home/h")
        s.system.perform(on: [a], work("a1", wait: held)) { _ in told.append("a1") }
        s.system.perform(on: [b], work("b1")) { _ in told.append("b1") }
        s.system.perform(on: [inA], work("a2")) { _ in told.append("a2") }
        s.system.perform(on: [home], work("h1")) { _ in told.append("h1") }
        s.system.perform(on: [], work("all")) { _ in told.append("all") }
        s.system.perform(on: [b], work("b2")) { _ in told.append("b2") }
        #expect(spin { told.contains("b1") && told.contains("h1") })
        _ = spin(until: { false }, seconds: 0.1)
        // The hung one holds up what is in it, and the one for everything
        // behind it, and what is behind that; not the others.
        #expect(Set(log.all) == ["b1", "h1"], "\(log.all)")
        held.open()
        #expect(spin { told.count == 6 })
        let order = log.all
        #expect(order.firstIndex(of: "a1")! < order.firstIndex(of: "a2")!)
        #expect(order.firstIndex(of: "a2")! < order.firstIndex(of: "all")!)
        #expect(order.firstIndex(of: "all")! < order.firstIndex(of: "b2")!, "\(order)")
    }

    @Test func emptyingTheTrashTakesOneVolumeAtATime() throws {
        let s = Setup()
        s.gate.open()
        s.system.worksAtOnce = true
        s.system.lookAtTrash {}
        let b = try #require(s.system.trashSeen.folders.first { $0.description.hasPrefix(s.b.description) })
        // Only that trash is emptied, and only if it is this person's.
        #expect(s.system.trash.empty(filesFolder: b).isEmpty)
        s.system.lookAtTrash {}
        #expect(Set(s.system.trashSeen.contents.map { String(decoding: $0.name, as: UTF8.self) }) == ["mine", "one"])
        let stranger = try #require(FilePath(s.box.string + "/home/files"))
        s.box.directory("home/files")
        s.box.file("home/files/notYours")
        #expect(s.system.trash.empty(filesFolder: stranger).isEmpty)
        #expect(FileOperations.exists(stranger.appending("notYours")!), "not a trash: left alone")
    }
}
