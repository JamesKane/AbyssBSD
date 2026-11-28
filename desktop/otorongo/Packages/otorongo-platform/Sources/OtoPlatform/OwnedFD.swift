// SPDX-License-Identifier: BSD-2-Clause

#if canImport(Glibc)
import Glibc
#endif

/// A file descriptor with one owner, closed when that owner is done with it.
///
/// Noncopyable, so the compiler, not a comment, says who closes it: a
/// descriptor handed over is gone from the giver, and one closed twice does
/// not compile. Use `raw` to pass it to a system call (the descriptor stays
/// owned), and `release()` to hand it to code that will close it itself.
@_spi(Otorongo)
public struct OwnedFD: ~Copyable {
    public let raw: Int32

    /// Take ownership of `raw`. A negative value owns nothing.
    public init(_ raw: Int32) { self.raw = raw }

    /// Give the descriptor up without closing it: the caller owns it now.
    public consuming func release() -> Int32 {
        let r = raw
        discard self
        return r
    }

    deinit { if raw >= 0 { close(raw) } }
}
