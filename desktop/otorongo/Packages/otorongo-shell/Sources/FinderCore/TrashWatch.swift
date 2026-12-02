// SPDX-License-Identifier: BSD-2-Clause
//
// Whether the Trash holds anything, for a program that must not wait on a
// disk (the Dock's tile): each trash is looked at by a thread of its own, so
// that a volume that hangs leaves the others to be told of. Asking again
// while a look is under way starts none.

import Foundation

package final class TrashWatch: @unchecked Sendable {
    private let trash: Trash
    private let lookAtVolume: @Sendable (Trash, FilePath) -> Trash.Part
    private let lock = NSLock()
    /// All under `lock`.
    private var home: Trash.Part?
    private var volumes: [FilePath: Trash.Part] = [:]
    private var lookingAtHome = false
    private var lookingAt: Set<FilePath> = []

    package init(trash: Trash, lookAtVolume: @escaping @Sendable (Trash, FilePath) -> Trash.Part = {
        $0.lookAtVolume($1)
    }) {
        self.trash = trash
        self.lookAtVolume = lookAtVolume
    }

    /// Whether it is empty, by what has been seen of each trash so far; nil
    /// before the home's has been.
    private func empty() -> Bool? {
        lock.withLock {
            guard let home else { return nil }
            return home.contents.isEmpty && volumes.values.allSatisfy { $0.contents.isEmpty }
        }
    }

    /// Look at each trash that isn't being looked at. `heard` is told what is
    /// known whenever a look ends, on the thread that looked: more than once,
    /// as the volumes answer.
    package func look(_ heard: @escaping @Sendable (Bool) -> Void) {
        let start = lock.withLock { () -> Bool in
            if lookingAtHome { return false }
            lookingAtHome = true
            return true
        }
        guard start else { return }
        let trash = trash, lookAtVolume = lookAtVolume
        Thread.detachNewThread { [self] in
            let found = trash.lookAtHome()
            let mounts = trash.volumes()
            let fresh: [FilePath] = lock.withLock {
                home = found
                lookingAtHome = false
                volumes = volumes.filter { mounts.contains($0.key) }
                return mounts.filter { lookingAt.insert($0).inserted }
            }
            if let known = empty() { heard(known) }
            for top in fresh {
                Thread.detachNewThread { [self] in
                    let part = lookAtVolume(trash, top)
                    lock.withLock {
                        volumes[top] = part
                        lookingAt.remove(top)
                    }
                    if let known = empty() { heard(known) }
                }
            }
        }
    }
}
