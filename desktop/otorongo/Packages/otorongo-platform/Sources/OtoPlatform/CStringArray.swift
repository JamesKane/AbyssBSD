// SPDX-License-Identifier: BSD-2-Clause

#if canImport(Glibc)
import Glibc
#elseif canImport(Darwin)
import Darwin
#endif

/// A NULL-terminated array of C strings that stays valid for its lifetime,
/// for `execve`, `posix_spawn` and the C spawners.
///
/// Every pointer must be live at once. A pointer taken inside `withCString`
/// is invalid once that closure returns, so mapping over borrowed buffers is
/// undefined behaviour however plausible it looks. Hence `strdup`.
/// **Build these before a fork, never after**: it allocates.
@_spi(Otorongo)
public final class CStringArray {
    private var storage: [UnsafeMutablePointer<CChar>?]

    public init(_ strings: [String]) {
        storage = strings.map { strdup($0) }
        storage.append(nil)
    }

    deinit { for p in storage { free(p) } }

    public var count: Int { storage.count - 1 }

    /// `char *const []`, as the C spawners and `execve` take it.
    public func withPointer<R>(_ body: (UnsafePointer<UnsafeMutablePointer<CChar>?>) throws -> R) rethrows -> R {
        try storage.withUnsafeBufferPointer { try body($0.baseAddress!) }
    }
}
