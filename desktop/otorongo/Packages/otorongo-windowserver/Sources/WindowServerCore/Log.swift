// SPDX-License-Identifier: BSD-2-Clause
//
// The WindowServer's log: one line to standard error per event, written
// with a single write(2) so lines from several processes don't interleave.
// Off the present path.

#if canImport(Glibc)
import Glibc
#endif

package enum ServerLog {
    package static func say(_ s: String) {
        var line = Array("WindowServer: \(s)\n".utf8)
        _ = unsafe line.withUnsafeMutableBufferPointer { unsafe write(2, $0.baseAddress, $0.count) }
    }

    /// With `OTO_WS_TRACE=1`: a line per window and effect event with a millisecond clock, for the
    /// real-session smokes (`tools/smoke/effects.sh`). Off, it is a single flag test.
    package static let tracing: Bool = unsafe getenv("OTO_WS_TRACE").map { unsafe String(cString: $0) == "1" } ?? false

    package static func trace(_ s: @autoclosure () -> String) {
        guard tracing else { return }
        say("trace \(Mono.now() / 1_000_000) \(s())")
    }
}
