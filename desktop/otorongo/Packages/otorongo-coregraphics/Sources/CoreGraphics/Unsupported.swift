// SPDX-License-Identifier: BSD-2-Clause
//
// No silent stubs (ARCHITECTURE §7): something an Otorongo kit accepts but
// cannot honour says so, once, on stderr, and then does the nearest
// documented thing. Shared by the kits above CoreGraphics (SPI).

import Foundation
import Synchronization

@_spi(Otorongo)
public enum Unsupported {
    private static let seen = Mutex<Set<String>>([])

    /// Report `what` once per process, naming the kit (`from`) and what is
    /// done `instead`.
    public static func note(_ what: String, instead: String, from kit: String = "CoreGraphics") {
        let first = seen.withLock { $0.insert(kit + "\u{0}" + what).inserted }
        guard first else { return }
        FileHandle.standardError.write(Data("\(kit): unsupported: \(what); \(instead) (first use only)\n".utf8))
    }
}
