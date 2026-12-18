// SPDX-License-Identifier: BSD-2-Clause
//
// A path as the system has it: bytes (PHASE4 S5.6). A name need not be text,
// so what is acted on is always the bytes, and a String is only ever made to
// show it.

/// An absolute path, with no trailing slash but the root's.
package struct FilePath: Hashable, Sendable, CustomStringConvertible {
    package let bytes: [UInt8]

    private static let slash = UInt8(ascii: "/")

    /// Nil unless `bytes` is an absolute path with no NUL, no empty, "." or
    /// ".." component.
    package init?(bytes: [UInt8]) {
        guard bytes.first == Self.slash, !bytes.contains(0) else { return nil }
        var kept: [UInt8] = []
        for part in bytes.split(separator: Self.slash, omittingEmptySubsequences: true) {
            guard Self.isName(part) else { return nil }
            kept.append(Self.slash)
            kept += part
        }
        self.bytes = kept.isEmpty ? [Self.slash] : kept
    }

    package init?(_ string: String) {
        self.init(bytes: Array(string.utf8))
    }

    private init(checked bytes: [UInt8]) { self.bytes = bytes }

    package static let root = FilePath(checked: [slash])

    /// Whether `name` can be one component: not empty, "." or "..", with no
    /// slash or NUL.
    package static func isName(_ name: some Collection<UInt8>) -> Bool {
        guard !name.isEmpty, !name.contains(slash), !name.contains(0) else { return false }
        return !(name.count <= 2 && name.allSatisfy { $0 == UInt8(ascii: ".") })
    }

    /// The file `name` in this folder; nil when `name` isn't one.
    package func appending(_ name: [UInt8]) -> FilePath? {
        guard Self.isName(name) else { return nil }
        return FilePath(checked: (self == .root ? [] : bytes) + [Self.slash] + name)
    }

    package func appending(_ name: String) -> FilePath? { appending(Array(name.utf8)) }

    /// The last component; empty for the root.
    package var name: [UInt8] {
        self == .root ? [] : Array(bytes[(bytes.lastIndex(of: Self.slash)! + 1)...])
    }

    /// The folder this is in; nil for the root.
    package var parent: FilePath? {
        guard self != .root else { return nil }
        let cut = bytes.lastIndex(of: Self.slash)!
        return cut == 0 ? .root : FilePath(checked: Array(bytes[..<cut]))
    }

    /// Whether this is `folder` or is somewhere in it, by their names alone.
    package func isWithin(_ folder: FilePath) -> Bool {
        folder == .root || bytes == folder.bytes
            || (bytes.count > folder.bytes.count && bytes.starts(with: folder.bytes)
                && bytes[folder.bytes.count] == Self.slash)
    }

    /// For showing: what isn't UTF-8 is replaced.
    package var description: String { String(decoding: bytes, as: UTF8.self) }

    /// As a string for what takes only strings; nil when the bytes aren't
    /// UTF-8, and a String would name another file.
    package var exactString: String? { String(validating: bytes, as: UTF8.self) }

    /// Run `body` with the path as C has it.
    package func withCString<T>(_ body: (UnsafePointer<CChar>) throws -> T) rethrows -> T {
        unsafe try (bytes + [0]).withUnsafeBufferPointer { buffer in
            unsafe try buffer.withMemoryRebound(to: CChar.self) { unsafe try body($0.baseAddress!) }
        }
    }
}
