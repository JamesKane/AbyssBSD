// SPDX-License-Identifier: BSD-2-Clause
//
// The Dock's view of the Trash (PHASE4 S5.6): a volume that hangs leaves the
// others to be told of.

import Foundation
import Testing
@testable import FinderCore

private final class Told: @unchecked Sendable {
    private let lock = NSLock()
    private var all: [Bool] = []
    func add(_ value: Bool) { lock.withLock { all.append(value) } }
    var values: [Bool] { lock.withLock { all } }
}

@Suite(.serialized) struct TrashWatchTests {
    private func wait(_ done: () -> Bool) -> Bool {
        let until = Date(timeIntervalSinceNow: 2)
        while !done(), Date() < until { Thread.sleep(forTimeInterval: 0.005) }
        return done()
    }

    @Test func aVolumeThatHangsStopsNobodyElsesBeingTold() throws {
        let box = Folder()
        let home = box.directory("home")
        let a = box.directory("volA"), b = box.directory("volB")
        let uid = getuid()
        for name in ["volA", "volB"] {
            box.directory("\(name)/.Trash-\(uid)/files")
            box.directory("\(name)/.Trash-\(uid)/info")
        }
        // Only the hung volume's trash has anything in it.
        box.file("volA/.Trash-\(uid)/files/one")
        let volumes = [a, b]
        let trash = Trash(home: home.appending("trash")!, user: home, volumes: { volumes })
        let release = DispatchSemaphore(value: 0)
        let lookups = Told()
        let watch = TrashWatch(trash: trash, lookAtVolume: { trash, top in
            if top == a {
                lookups.add(true)
                release.wait()
            }
            return trash.lookAtVolume(top)
        })
        defer { for _ in 0..<4 { release.signal() } }
        let told = Told()
        watch.look { told.add($0) }
        // Home and the second volume are empty, and are said so while the
        // first waits; asking again starts no second look of it.
        #expect(wait { told.values.count >= 2 })
        #expect(told.values.allSatisfy { $0 })
        watch.look { told.add($0) }
        Thread.sleep(forTimeInterval: 0.05)
        #expect(lookups.values.count == 1)
        release.signal()
        #expect(wait { told.values.last == false })
    }
}
