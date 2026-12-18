// SPDX-License-Identifier: BSD-2-Clause
//
// The `zwlr_foreign_toplevel_manager_v1` client (wlr-foreign-toplevel-management,
// a standard protocol: ADR-0004). The Dock reads every window through it and
// tells the WindowServer where each window's tile is (`set_rectangle`), so a
// minimise or restore flies to the real tile. Only a shell's privileged
// connection is offered it. Bound only when asked for (`bindForeignToplevels`).

import CWaylandClient
import CWaylandProtocols

/// One window as the manager lists it.
public struct ForeignToplevelInfo: Equatable, Sendable {
    /// Ours, from 1, never reused: the protocol has no number for a window.
    public var id: UInt32
    public var title: String
    public var appID: String
    public var isMinimized: Bool
    public init(id: UInt32, title: String, appID: String, isMinimized: Bool) {
        self.id = id; self.title = title; self.appID = appID; self.isMinimized = isMinimized
    }
}

@safe // wraps Wayland client objects it creates and destroys itself; pointer members are unsafe-typed, so each dereference is marked `unsafe`
final class ForeignHandleRecord {
    let proxy: OpaquePointer
    var info: ForeignToplevelInfo
    var pending: ForeignToplevelInfo
    var announced = false
    weak var owner: ForeignToplevelClient?
    init(proxy: OpaquePointer, id: UInt32) {
        unsafe self.proxy = unsafe proxy
        info = ForeignToplevelInfo(id: id, title: "", appID: "", isMinimized: false)
        pending = info
    }
}

/// The bound manager. It lasts as long as its `Display`.
@safe // wraps Wayland client objects it creates and destroys itself; pointer members are unsafe-typed, so each dereference is marked `unsafe`
public final class ForeignToplevelClient {
    private unowned let display: Display
    private let proxy: OpaquePointer
    private var records: [ForeignHandleRecord] = []
    private var lastID: UInt32 = 0
    /// Every window, in the order they were announced, after each change.
    public var onChange: (([ForeignToplevelInfo]) -> Void)?

    public var toplevels: [ForeignToplevelInfo] { records.filter(\.announced).map(\.info) }

    init(display: Display, proxy: OpaquePointer) {
        self.display = display
        unsafe self.proxy = unsafe proxy
        // Every event has a handler: libwayland aborts on a missing one.
        let l = unsafe display.listeners.shared("zwlr_foreign_toplevel_manager_v1") {
            () -> zwlr_foreign_toplevel_manager_v1_listener in
            var ml = zwlr_foreign_toplevel_manager_v1_listener()
            unsafe ml.toplevel = { data, _, handle in
                guard let data = unsafe data, let handle = unsafe handle else { return }
                unsafe Unmanaged<ForeignToplevelClient>.fromOpaque(data).takeUnretainedValue().added(handle)
            }
            unsafe ml.finished = { _, _ in }
            return ml
        }
        unsafe wcAttach(proxy, l, Unmanaged.passUnretained(self).toOpaque())
    }

    private func added(_ handle: OpaquePointer) {
        lastID += 1
        let r = unsafe ForeignHandleRecord(proxy: handle, id: lastID)
        records.append(r)
        let l = unsafe display.listeners.shared("zwlr_foreign_toplevel_handle_v1") {
            () -> zwlr_foreign_toplevel_handle_v1_listener in
            var hl = zwlr_foreign_toplevel_handle_v1_listener()
            unsafe hl.title = { data, _, title in
                guard let data = unsafe data, let title = unsafe title else { return }
                unsafe Unmanaged<ForeignHandleRecord>.fromOpaque(data).takeUnretainedValue().pending.title = String(cString: title)
            }
            unsafe hl.app_id = { data, _, appID in
                guard let data = unsafe data, let appID = unsafe appID else { return }
                unsafe Unmanaged<ForeignHandleRecord>.fromOpaque(data).takeUnretainedValue().pending.appID = String(cString: appID)
            }
            unsafe hl.output_enter = { _, _, _ in }
            unsafe hl.output_leave = { _, _, _ in }
            unsafe hl.state = { data, _, array in
                guard let data = unsafe data, let array = unsafe array else { return }
                let r = unsafe Unmanaged<ForeignHandleRecord>.fromOpaque(data).takeUnretainedValue()
                var minimized = false
                let count = unsafe array.pointee.size / MemoryLayout<UInt32>.size
                if let base = unsafe array.pointee.data {
                    let states = unsafe base.assumingMemoryBound(to: UInt32.self)
                    for i in 0..<count where unsafe states[i] == ZWLR_FOREIGN_TOPLEVEL_HANDLE_V1_STATE_MINIMIZED.rawValue {
                        minimized = true
                    }
                }
                r.pending.isMinimized = minimized
            }
            unsafe hl.done = { data, _ in
                guard let data = unsafe data else { return }
                let r = unsafe Unmanaged<ForeignHandleRecord>.fromOpaque(data).takeUnretainedValue()
                r.info = r.pending
                r.announced = true
                r.owner?.changed()
            }
            unsafe hl.closed = { data, _ in
                guard let data = unsafe data else { return }
                let r = unsafe Unmanaged<ForeignHandleRecord>.fromOpaque(data).takeUnretainedValue()
                r.owner?.remove(r)
            }
            unsafe hl.parent = { _, _, _ in }
            return hl
        }
        r.owner = self
        unsafe wcAttach(handle, l, Unmanaged.passUnretained(r).toOpaque())
    }

    fileprivate func changed() { onChange?(toplevels) }

    fileprivate func remove(_ r: ForeignHandleRecord) {
        guard let i = records.firstIndex(where: { $0 === r }) else { return }
        records.remove(at: i)
        unsafe zwlr_foreign_toplevel_handle_v1_destroy(r.proxy)
        r.owner = nil
        if r.announced { changed() }
    }

    /// Say where window `id`'s tile is, in `surface`'s coordinates (from its
    /// top left, in points): where its minimise and restore go. A zero
    /// width or height takes it back.
    public func setRectangle(of id: UInt32, on layer: LayerWindow, x: Int32, y: Int32, width: Int32, height: Int32) {
        guard display.isConnected, let r = records.first(where: { $0.info.id == id }) else { return }
        unsafe zwlr_foreign_toplevel_handle_v1_set_rectangle(r.proxy, layer.surface, x, y, width, height)
        display.requestsQueued()
    }

    /// Ask for window `id` to be minimised or restored.
    public func setMinimized(_ id: UInt32, _ minimized: Bool) {
        guard display.isConnected, let r = records.first(where: { $0.info.id == id }) else { return }
        if minimized { unsafe zwlr_foreign_toplevel_handle_v1_set_minimized(r.proxy) }
        else { unsafe zwlr_foreign_toplevel_handle_v1_unset_minimized(r.proxy) }
        display.requestsQueued()
    }
}

extension Display {
    /// The standard window list, with its `set_rectangle`. Nil when the
    /// compositor offers it to no one on this connection. Events arrive
    /// once the run loop turns: set `onChange` at once.
    public func bindForeignToplevels() -> ForeignToplevelClient? {
        if let foreignToplevels { return foreignToplevels }
        guard isConnected, let global = foreignToplevelGlobal,
              let proxy = unsafe wcBind(registry, global.name, wc_foreign_toplevel_manager_iface, global.version) else { return nil }
        let c = unsafe ForeignToplevelClient(display: self, proxy: proxy)
        foreignToplevels = c
        requestsQueued()
        return c
    }
}
