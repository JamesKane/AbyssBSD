// SPDX-License-Identifier: BSD-2-Clause
//
// Drag and drop on the data device (PHASE4 S5.5), by `wayland.xml`'s rules:
//
// - A drag starts from the surface and the serial of a press this client was
//   given. The XML promises nothing for one that doesn't; our WindowServer
//   destroys its source, which is cancelled.
// - A destination answers `enter` and each `motion` with `accept` (a type,
//   or none) and `set_actions`. `finish` is sent only after a drop it took,
//   having accepted a type and been told an action; else the offer is just
//   destroyed, and the source hears `cancelled`.
// - A source lives until `dnd_finished` or `cancelled`. Neither need come (a
//   destination that takes the drop and then says nothing), so a source is
//   also destroyed, which ends the drag, once a button reaches us again.
//   Below version 3 neither comes at all, and there is no drag. (No key
//   reaches a client while a drag is carried: only the compositor could call
//   one off by Escape.)
//
// A drag of our own is known by the mark among its types. Its data is never
// read back through a pipe: the one thread would wait on itself.

import Foundation
import CWaylandProtocols
@_spi(Otorongo) import OtoPlatform

/// What a drop may do, as `wl_data_device_manager.dnd_action` numbers it.
public struct DragActions: OptionSet, Sendable {
    public let rawValue: UInt32
    public init(rawValue: UInt32) { self.rawValue = rawValue }
    public static let copy = DragActions(rawValue: 1)
    public static let move = DragActions(rawValue: 2)
}

/// A drag over one of our surfaces.
public struct DragEvent {
    public enum Kind: Sendable { case enter, motion, leave, drop }
    public let kind: Kind
    /// The window's or layer's surface it is over; nil for any other, and on
    /// leaving.
    public let window: Surface?
    /// In the surface's coordinates, from its top left.
    public let x, y: Double
    /// The MIME types offered, ours without the mark.
    public let types: [String]
    /// Whether this client's own source is being dragged.
    public let isOwn: Bool
    public let sourceActions: DragActions
}

/// What the client says to one. For a drop, `type` non-nil says it was
/// taken.
public struct DragAnswer: Sendable {
    public var type: String?
    public var actions: DragActions
    public var preferred: DragActions
    public init(type: String? = nil, actions: DragActions = [], preferred: DragActions = []) {
        self.type = type; self.actions = actions; self.preferred = preferred
    }
    public static let refusal = DragAnswer()
}

/// The picture under the pointer: its size in points, and what draws it.
public struct DragIcon {
    public var width, height: Int
    public var draw: (PixelBuffer) -> Void
    public init(width: Int, height: Int, draw: @escaping (PixelBuffer) -> Void) {
        self.width = width; self.height = height; self.draw = draw
    }
}

/// The destination's side of the drag over us.
@safe // a value of plain fields plus the offer pointer, which is unsafe-typed: every use of it is marked `unsafe`; the type is internal and dropped when the offer is destroyed
struct IncomingDrag {
    var offer: OpaquePointer
    var serial: UInt32
    var window: Surface?
    var x = 0.0, y = 0.0
    var types: [String]
    var isOwn: Bool
    /// What the compositor last said a drop would do.
    var action: DragActions = []
    var sourceActions: DragActions
    var accepted = false
}

/// The source's side of the drag we started.
@safe // owns its data source, destroyed once by destroy()
final class OutgoingDrag {
    let source: OpaquePointer
    let provide: (String) -> [UInt8]?
    let ended: (DragActions) -> Void
    var action: DragActions = []
    var icon: OpaquePointer?
    var buffer: ShmBuffer?

    init(source: OpaquePointer, provide: @escaping (String) -> [UInt8]?, ended: @escaping (DragActions) -> Void) {
        unsafe self.source = unsafe source; self.provide = provide; self.ended = ended
    }

    func destroy() {
        unsafe wl_data_source_destroy(source)
        if let icon = unsafe icon { unsafe wl_surface_destroy(icon) }
        buffer?.destroy()
        unsafe icon = nil
        buffer = nil
    }
}

extension Clipboard {
    // MARK: The source

    /// Drag `mimes` out of `window`, from the latest press. `provide` gives
    /// the bytes a destination asks for. `ended` hears once what was done:
    /// nothing, when no drop was taken. False when no drag was started.
    public func startDrag(_ mimes: [String], actions: DragActions, from window: Surface, icon: DragIcon?,
                          provide: @escaping (String) -> [UInt8]?, ended: @escaping (DragActions) -> Void) -> Bool {
        guard outgoing == nil, !window.tornDown, unsafe wl_data_device_manager_get_version(manager) >= 3,
              let source = unsafe wl_data_device_manager_create_data_source(manager) else { return false }
        let drag = unsafe OutgoingDrag(source: source, provide: provide, ended: ended)
        outgoing = drag
        unsafe wcAttach(source, display.listeners.shared("wl_data_source.drag", Self.dragSourceListener),
                 unsafe Unmanaged.passUnretained(self).toOpaque())
        for type in mimes + [dragMark] { unsafe type.withCString { unsafe wl_data_source_offer(source, $0) } }
        unsafe wl_data_source_set_actions(source, actions.rawValue)
        if let icon, let compositor = unsafe display.compositor { unsafe drag.icon = unsafe wl_compositor_create_surface(compositor) }
        unsafe wl_data_device_start_drag(device, source, window.surface, drag.icon, display.lastPressSerial)
        // The surface has its role now; its picture follows.
        if let icon, let surface = unsafe drag.icon,
           let buffer = ShmBuffer(display: display, width: Int32(icon.width), height: Int32(icon.height)) {
            drag.buffer = buffer
            unsafe icon.draw(PixelBuffer(data: buffer.data, width: buffer.width, height: buffer.height,
                                  stride: buffer.stride, scale: 1))
            unsafe wl_surface_attach(surface, buffer.wlBuffer, 0, 0)
            unsafe wl_surface_damage(surface, 0, 0, buffer.width, buffer.height)
            unsafe wl_surface_commit(surface)
        }
        display.flush()
        return true
    }

    /// Call off the drag we started, if there is one: nothing was done.
    func cancelDrag() {
        guard let drag = outgoing else { return }
        unsafe endDrag(drag.source, [])
    }

    private static func dragSourceListener() -> wl_data_source_listener {
        var l = wl_data_source_listener()
        unsafe l.send = { data, source, mime, fd in
            guard let data = unsafe data, let mime = unsafe mime else { close(fd); return }
            let c = unsafe Unmanaged<Clipboard>.fromOpaque(data).takeUnretainedValue()
            guard let drag = c.outgoing, unsafe drag.source == source, let bytes = unsafe drag.provide(String(cString: mime)) else {
                close(fd)
                return
            }
            Clipboard.send(bytes, to: fd, timeoutMs: Clipboard.writeTimeoutMs)
        }
        unsafe l.cancelled = { data, source in
            guard let data = unsafe data else { return }
            unsafe Unmanaged<Clipboard>.fromOpaque(data).takeUnretainedValue().endDrag(source, [])
        }
        unsafe l.dnd_finished = { data, source in
            guard let data = unsafe data else { return }
            let c = unsafe Unmanaged<Clipboard>.fromOpaque(data).takeUnretainedValue()
            unsafe c.endDrag(source, c.outgoing?.action ?? [])
        }
        unsafe l.action = { data, source, action in
            guard let data = unsafe data else { return }
            let c = unsafe Unmanaged<Clipboard>.fromOpaque(data).takeUnretainedValue()
            if unsafe c.outgoing?.source == source { c.outgoing?.action = DragActions(rawValue: action) }
        }
        unsafe l.target = { _, _, _ in }
        unsafe l.dnd_drop_performed = { _, _ in }
        return l
    }

    private func endDrag(_ source: OpaquePointer?, _ done: DragActions) {
        guard let drag = outgoing, unsafe drag.source == source else { return }
        outgoing = nil
        drag.destroy()
        display.flush()
        drag.ended(done)
    }

    // MARK: The destination

    func dragEntered(serial: UInt32, surface: OpaquePointer?, x: Double, y: Double, offer: OpaquePointer?) {
        // One at a time: while a drop is being taken, another is refused.
        if dropping {
            if let offer = unsafe offer { unsafe wl_data_offer_destroy(offer) }
            return
        }
        dragLeft()
        guard let offer = unsafe offer else { return }
        let own = pendingTypes.contains(dragMark)
        incoming = unsafe IncomingDrag(offer: offer, serial: serial, window: display.anySurface(of: surface), x: x, y: y,
                                types: pendingTypes.filter { !$0.hasPrefix(Self.markPrefix) }, isOwn: own,
                                sourceActions: DragActions(rawValue: pendingSourceActions))
        apply(tell(.enter))
    }

    func dragMoved(x: Double, y: Double) {
        guard incoming != nil else { return }
        incoming?.x = x
        incoming?.y = y
        apply(tell(.motion))
    }

    func dragLeft() {
        // What is told of a drop may turn the run loop, and a leave come
        // then: the drop's offer must last until it is answered.
        guard incoming != nil, !dropping else { return }
        _ = tell(.leave)
        forgetIncoming()
    }

    func dragDropped() {
        guard incoming != nil, !dropping else { return }
        dropping = true
        defer { dropping = false }
        let answer = tell(.drop)
        // What was told of the drop may have ended it.
        guard let drag = incoming else { return }
        if answer.type != nil, drag.accepted, !drag.action.isEmpty, unsafe wl_data_offer_get_version(drag.offer) >= 3 {
            unsafe wl_data_offer_finish(drag.offer)
        }
        forgetIncoming()
        display.flush()
    }

    private func tell(_ kind: DragEvent.Kind) -> DragAnswer {
        guard let drag = incoming else { return .refusal }
        return onDrag?(DragEvent(kind: kind, window: kind == .leave ? nil : drag.window, x: drag.x, y: drag.y,
                                 types: drag.types, isOwn: drag.isOwn, sourceActions: drag.sourceActions)) ?? .refusal
    }

    private func apply(_ answer: DragAnswer) {
        guard let drag = incoming else { return }
        incoming?.accepted = answer.type != nil
        if let type = answer.type {
            unsafe type.withCString { unsafe wl_data_offer_accept(drag.offer, drag.serial, $0) }
        } else {
            unsafe wl_data_offer_accept(drag.offer, drag.serial, nil)
        }
        if unsafe wl_data_offer_get_version(drag.offer) >= 3 {
            // Only what the enum has, and the preferred one among them.
            let actions = answer.actions.intersection([.copy, .move])
            var preferred = answer.preferred.intersection(actions)
            if preferred.rawValue.nonzeroBitCount > 1 { preferred = .copy }
            unsafe wl_data_offer_set_actions(drag.offer, actions.rawValue, preferred.rawValue)
        }
        display.flush()
    }

    func forgetIncoming() {
        guard let drag = incoming else { return }
        incoming = nil
        unsafe wl_data_offer_destroy(drag.offer)
    }

    /// Ask the source of the drag over us for `mime`: the end of a pipe to
    /// read it from, as `receive`. Not for a drag of our own.
    public func receiveDragged(_ mime: String) -> Int32? {
        guard let drag = incoming, !drag.isOwn, drag.types.contains(mime),
              let ends = try? Platform.closeOnExecPipe() else { return nil }
        unsafe mime.withCString { unsafe wl_data_offer_receive(drag.offer, $0, ends.write) }
        display.flush()
        close(ends.write)
        return ends.read
    }
}
