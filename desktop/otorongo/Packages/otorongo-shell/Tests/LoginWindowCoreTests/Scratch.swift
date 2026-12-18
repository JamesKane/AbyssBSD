// SPDX-License-Identifier: BSD-2-Clause
//
// Where this target's tests make scratch files and sockets: $TMPDIR, not a
// literal /tmp, which is memory-backed on the development box. A socket path
// is limited to about 108 bytes, so a long $TMPDIR is passed over.

import Foundation

let scratchBase: String = {
    guard var base = ProcessInfo.processInfo.environment["TMPDIR"], !base.isEmpty, base.utf8.count <= 60 else {
        return "/tmp"
    }
    while base.count > 1 && base.hasSuffix("/") { base.removeLast() }
    return base
}()
