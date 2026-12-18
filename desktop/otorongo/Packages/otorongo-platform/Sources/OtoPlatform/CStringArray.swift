// SPDX-License-Identifier: BSD-2-Clause

#if canImport(Glibc)
import Glibc
#endif

/// A NULL-terminated array of C strings that stays valid for its lifetime,
/// for `execve`, `posix_spawn` and the C spawners.
///
/// Every pointer must be live at once. A pointer taken inside `withCString`
/// is invalid once that closure returns, so mapping over borrowed buffers is
/// undefined behaviour however plausible it looks. Hence one copy each, here.
/// **Build these before a fork, never after**: it allocates.
///
/// The strings are bytes: an environment variable that is not UTF-8 reaches
/// the child as it was. A string with a NUL inside cannot be a C string, so
/// it is refused rather than silently cut short.
@_spi(Otorongo)
@safe public struct CStringArray: ~Copyable {
    private let storage: UnsafeMutableBufferPointer<UnsafeMutablePointer<CChar>?>

    /// nil when an item contains a NUL byte, or memory runs out.
    public init?(_ items: [[UInt8]]) {
        let buf = UnsafeMutableBufferPointer<UnsafeMutablePointer<CChar>?>.allocate(capacity: items.count + 1)
        unsafe buf.initialize(repeating: nil)
        for (i, item) in items.enumerated() {
            guard !item.contains(0), let raw = unsafe malloc(item.count + 1) else {
                for unsafe p in unsafe buf { unsafe free(p) }
                unsafe buf.deallocate()
                return nil
            }
            let bytes = unsafe raw.bindMemory(to: UInt8.self, capacity: item.count + 1)
            if !item.isEmpty {
                unsafe item.withUnsafeBufferPointer { unsafe bytes.initialize(from: $0.baseAddress!, count: $0.count) }
            }
            unsafe bytes[item.count] = 0
            unsafe buf[i] = unsafe UnsafeMutableRawPointer(bytes).assumingMemoryBound(to: CChar.self)
        }
        unsafe storage = unsafe buf
    }

    /// nil when a string contains a NUL, or memory runs out.
    public init?(_ strings: [String]) {
        self.init(strings.map { Array($0.utf8) })
    }

    deinit {
        for unsafe p in unsafe storage { unsafe free(p) }
        unsafe storage.deallocate()
    }

    public var count: Int { unsafe storage.count - 1 }

    /// `char *const []`, as the C spawners and `execve` take it.
    public borrowing func withPointer<R, E: Error>(
        _ body: (UnsafePointer<UnsafeMutablePointer<CChar>?>) throws(E) -> R
    ) throws(E) -> R {
        unsafe try body(UnsafePointer(storage.baseAddress!))
    }
}
