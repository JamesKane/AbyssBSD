// SPDX-License-Identifier: BSD-2-Clause

#if canImport(Glibc)
import Glibc
#endif

/// A failed system call: which call, and its errno.
@_spi(Otorongo)
public struct SystemError: Error, Equatable, CustomStringConvertible, Sendable {
    public let call: String
    public let errno: Int32

    public init(_ call: String, errno: Int32) {
        self.call = call
        self.errno = errno
    }

    /// The current `errno`, captured now.
    public static func last(_ call: String) -> SystemError {
        SystemError(call, errno: currentErrno())
    }

    /// The text for an errno value.
    public static func text(_ errno: Int32) -> String { unsafe String(cString: strerror(errno)) }

    public var description: String { "\(call): \(SystemError.text(errno))" }
}

// `errno` is shadowed by the property inside SystemError.
private func currentErrno() -> Int32 { errno }
