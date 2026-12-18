// SPDX-License-Identifier: BSD-2-Clause
//
// Folders that say when they change (PHASE6 S5), in place of reading their
// modification times every two seconds. inotify beneath on Linux, kqueue on
// FreeBSD (oto_watch.c). One descriptor serves all the folders; it can be
// polled, so a run loop sleeps until something happens.
//
// It says which folder changed, not what changed: the caller reads the folder
// again. Many changes between two reads are one report.

internal import COtoPlatform
#if canImport(Glibc)
import Glibc
#endif

@_spi(Otorongo)
public final class DirectoryWatcher {
    /// Poll this for readability.
    public let descriptor: Int32
    private var ids: [String: Int32] = [:]
    private var paths: [Int32: String] = [:]

    /// Nil when the system cannot watch (no inotify or kqueue, or no descriptors left).
    public init?() {
        let fd = oto_watch_open()
        guard fd >= 0 else { return nil }
        descriptor = fd
    }

    deinit {
        for id in ids.values { _ = oto_watch_remove(descriptor, id) }
        close(descriptor)
    }

    /// Watch a folder; false if it cannot be (not a folder, no permission, the system's limit).
    @discardableResult
    public func watch(_ path: String) -> Bool {
        if ids[path] != nil { return true }
        let id = unsafe oto_watch_add(descriptor, path)
        guard id >= 0 else { return false }
        ids[path] = id
        paths[id] = path
        return true
    }

    public func unwatch(_ path: String) {
        guard let id = ids.removeValue(forKey: path) else { return }
        paths[id] = nil
        _ = oto_watch_remove(descriptor, id)
    }

    /// Watch exactly these folders: the others are let go.
    public func setWatched(_ wanted: Set<String>) {
        for p in ids.keys where !wanted.contains(p) { unwatch(p) }
        for p in wanted { watch(p) }
    }

    public var watched: Set<String> { Set(ids.keys) }

    /// The folders that changed since the last call; never blocks.
    public func changed() -> [String] {
        var out = [Int32](repeating: 0, count: 64)
        let n = unsafe out.withUnsafeMutableBufferPointer { unsafe oto_watch_read(descriptor, $0.baseAddress, $0.count) }
        guard n > 0 else { return [] }
        return out.prefix(Int(n)).compactMap { paths[$0] }
    }
}
