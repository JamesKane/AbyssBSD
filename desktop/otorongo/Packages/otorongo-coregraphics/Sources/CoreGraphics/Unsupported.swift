// SPDX-License-Identifier: BSD-2-Clause
//
// No silent stubs (ARCHITECTURE §7): something Otorongo's CoreGraphics
// accepts but cannot honour says so, once, on stderr, and then does the
// nearest documented thing.

import Foundation
import Synchronization

enum Unsupported {
    private static let seen = Mutex<Set<String>>([])

    static func note(_ what: String, instead: String) {
        let first = seen.withLock { $0.insert(what).inserted }
        guard first else { return }
        FileHandle.standardError.write(Data("CoreGraphics: unsupported: \(what); \(instead) (first use only)\n".utf8))
    }
}
