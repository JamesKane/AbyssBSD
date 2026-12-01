// SPDX-License-Identifier: BSD-2-Clause
//
// The clipboard, client side: the selection, by MIME type (P3.1, S4.1). From
// ADE's `surface/Clipboard.swift` (381a0bc4), relicensed BSD-2-Clause by the
// owner; drag and drop comes with NSDragging in Phase 5, and the pasteboard
// service (`pbs`) in Phase 4. What the types mean is the caller's affair.
//
// A selection is a promise by its source to write bytes into a descriptor
// when asked, so a paste is "make a pipe, hand one end over, read the
// other". Lessons kept: flush before reading and close our write end, or the
// read never ends; never read a selection we own, which would ask this very
// thread to answer (ADE P9.1); the serial must be from input we received.
// Every data-device slot is filled (§2.3); a drag passing over us is
// refused and its offer destroyed.

import Foundation
import CWaylandProtocols
@_spi(Otorongo) import OtoPlatform

public final class Clipboard {
    private let manager: OpaquePointer
    private let device: OpaquePointer
    private unowned let display: Display

    private var currentOffer: OpaquePointer?
    private var selectionTypes: [String] = []
    private var pendingTypes: [String] = []
    private var dragOffer: OpaquePointer?
    private var ownedSource: OpaquePointer?
    private var provide: ((String) -> [UInt8]?)?
    /// A name every offer of ours carries beside its types, so that a
    /// selection is known for ours by what it says, not by our having made a
    /// source: the server may refuse one without a word.
    private let mark = "\(Clipboard.markPrefix)\(getpid()).\(UInt64.random(in: .min ... .max))"
    public static let markPrefix = "application/x-otorongo-source;"

    /// Whether the selection is the one this client set.
    public private(set) var ownsSelection = false
    /// Called when the selection changes, or this client loses it.
    public var onChange: (() -> Void)?

    init?(display: Display, manager: OpaquePointer, seat: OpaquePointer) {
        guard let d = wl_data_device_manager_get_data_device(manager, seat) else { return nil }
        self.display = display
        self.manager = manager
        device = d
        wcAttach(d, display.listeners.shared("wl_data_device", Self.deviceListener),
                 Unmanaged.passUnretained(self).toOpaque())
    }

    deinit {
        if let s = ownedSource { wl_data_source_destroy(s) }
        if let o = currentOffer { wl_data_offer_destroy(o) }
        if let o = dragOffer { wl_data_offer_destroy(o) }
        // `release` exists from data device manager v2.
        if wl_data_device_get_version(device) >= 2 { wl_data_device_release(device) } else { wl_data_device_destroy(device) }
    }

    private static func deviceListener() -> wl_data_device_listener {
        var l = wl_data_device_listener()
        l.data_offer = { data, _, offer in
            guard let data, let offer else { return }
            Unmanaged<Clipboard>.fromOpaque(data).takeUnretainedValue().beginOffer(offer)
        }
        l.selection = { data, _, offer in
            guard let data else { return }
            Unmanaged<Clipboard>.fromOpaque(data).takeUnretainedValue().adoptSelection(offer)
        }
        // A drag over one of our surfaces: refused for now (Phase 5).
        l.enter = { data, _, serial, _, _, _, offer in
            guard let data else { return }
            let c = Unmanaged<Clipboard>.fromOpaque(data).takeUnretainedValue()
            if let old = c.dragOffer, old != offer { wl_data_offer_destroy(old) }
            c.dragOffer = offer
            if let offer { wl_data_offer_accept(offer, serial, nil) }
        }
        l.leave = { data, _ in
            guard let data else { return }
            Unmanaged<Clipboard>.fromOpaque(data).takeUnretainedValue().releaseDrag()
        }
        l.motion = { _, _, _, _, _ in }
        l.drop = { data, _ in
            guard let data else { return }
            Unmanaged<Clipboard>.fromOpaque(data).takeUnretainedValue().releaseDrag()
        }
        return l
    }

    private func releaseDrag() {
        if let o = dragOffer { wl_data_offer_destroy(o) }
        dragOffer = nil
    }

    private func beginOffer(_ offer: OpaquePointer) {
        pendingTypes = []
        wcAttach(offer, display.listeners.shared("wl_data_offer") { () -> wl_data_offer_listener in
            var ol = wl_data_offer_listener()
            ol.offer = { data, _, mime in
                guard let data, let mime else { return }
                Unmanaged<Clipboard>.fromOpaque(data).takeUnretainedValue().pendingTypes.append(String(cString: mime))
            }
            ol.source_actions = { _, _, _ in }
            ol.action = { _, _, _ in }
            return ol
        }, Unmanaged.passUnretained(self).toOpaque())
    }

    private func adoptSelection(_ offer: OpaquePointer?) {
        if let old = currentOffer, old != offer { wl_data_offer_destroy(old) }
        currentOffer = offer
        let types = offer == nil ? [] : pendingTypes
        ownsSelection = ownedSource != nil && types.contains(mark)
        selectionTypes = types.filter { !$0.hasPrefix(Self.markPrefix) }
        onChange?()
    }

    /// The names the selection is offered under: none with no selection.
    public var offeredTypes: [String] { currentOffer == nil ? [] : selectionTypes }

    /// How long a read waits for an owner that stops sending, and how much
    /// it takes from one: another application may be stalled or hostile.
    public static let readTimeout = 1.0
    static let readTimeoutMs = Int32(readTimeout * 1000)
    /// And how long one takes at most, so that a peer that sends a byte at a
    /// time can't hold the reader.
    static let readLimitMs = 5000
    static let writeTimeoutMs: Int32 = 10_000
    static let maxBytes = 16 << 20

    /// Ask the selection's owner for `mime`: the end of a pipe to read it
    /// from (and close), nil with no selection. Not for a selection this
    /// client owns, which it would have to answer while waiting.
    public func receive(_ mime: String) -> Int32? {
        guard !ownsSelection, let offer = currentOffer else { return nil }
        // Close-on-exec: something started meanwhile with the write end would
        // keep the read from ending.
        guard let ends = try? Platform.closeOnExecPipe() else { return nil }
        mime.withCString { wl_data_offer_receive(offer, $0, ends.write) }
        display.flush()
        close(ends.write)
        return ends.read
    }

    /// All that comes from a descriptor `receive` gave: nil when it doesn't
    /// all come, or is too big. Any thread may call it.
    public static func readToEnd(_ fd: Int32) -> [UInt8]? {
        readToEnd(fd, timeoutMs: readTimeoutMs, limit: maxBytes)
    }

    /// All of `fd` up to its end: nil if more than `limit` bytes come, or if
    /// nothing does for `timeoutMs`.
    static func readToEnd(_ fd: Int32, timeoutMs: Int32, limit: Int, withinMs: Int = readLimitMs) -> [UInt8]? {
        let end = ContinuousClock.now + .milliseconds(withinMs)
        var out: [UInt8] = []
        var buf = [UInt8](repeating: 0, count: 4096)
        while true {
            var wait = pollfd(fd: fd, events: Int16(POLLIN), revents: 0)
            let ready = poll(&wait, 1, timeoutMs)
            if ready < 0, errno == EINTR { continue }
            if ready <= 0 || ContinuousClock.now >= end { return nil }
            let n = buf.withUnsafeMutableBytes { read(fd, $0.baseAddress, $0.count) }
            if n < 0, errno == EINTR || errno == EAGAIN { continue }
            if n < 0 { return nil }
            if n == 0 { return out }
            guard out.count + n <= limit else { return nil }
            out.append(contentsOf: buf[0..<n])
        }
    }

    /// `send`, with the time a stalled reader of a selection is given.
    public static func serve(_ bytes: [UInt8], to fd: Int32, done: (@Sendable () -> Void)? = nil) {
        send(bytes, to: fd, timeoutMs: writeTimeoutMs, done: done)
    }

    /// Send `bytes` down `fd` and close it, on a thread of its own: a reader
    /// that stalls holds up nothing, and one that has gone raises `SIGPIPE`,
    /// blocked here so that it ends the write and not the program. A reader
    /// that takes nothing for `timeoutMs` is given up on. `done` is called
    /// on that thread once `fd` is closed.
    static func send(_ bytes: [UInt8], to fd: Int32, timeoutMs: Int32, done: (@Sendable () -> Void)? = nil) {
        Thread.detachNewThread {
            var pipes = sigset_t()
            sigemptyset(&pipes)
            sigaddset(&pipes, SIGPIPE)
            pthread_sigmask(SIG_BLOCK, &pipes, nil)
            let flags = fcntl(fd, F_GETFL, 0)
            if flags >= 0 { _ = fcntl(fd, F_SETFL, flags | O_NONBLOCK) }
            var off = 0
            while off < bytes.count {
                var wait = pollfd(fd: fd, events: Int16(POLLOUT), revents: 0)
                let ready = poll(&wait, 1, timeoutMs)
                if ready < 0, errno == EINTR { continue }
                if ready <= 0 { break }
                let n = bytes.withUnsafeBytes { write(fd, $0.baseAddress! + off, $0.count - off) }
                if n < 0, errno == EINTR || errno == EAGAIN { continue }
                if n <= 0 { break }
                off += n
            }
            close(fd)       // EOF is the end of the message
            done?()
        }
    }

    /// Make the selection this client's, offered under `mimes`, quoting the
    /// latest input serial (the compositor checks it). `provide` gives the
    /// bytes when asked, on the thread that dispatches the connection. False
    /// when the compositor refuses a source.
    @discardableResult
    public func offer(_ mimes: [String], provide: @escaping (String) -> [UInt8]?) -> Bool {
        guard let source = wl_data_device_manager_create_data_source(manager) else { return false }
        if let old = ownedSource { wl_data_source_destroy(old) }
        ownedSource = source
        self.provide = provide
        ownsSelection = true
        wcAttach(source, display.listeners.shared("wl_data_source") { () -> wl_data_source_listener in
            var sl = wl_data_source_listener()
            sl.send = { data, source, mime, fd in
                guard let data, let mime else { close(fd); return }
                let c = Unmanaged<Clipboard>.fromOpaque(data).takeUnretainedValue()
                guard c.ownedSource == source, let bytes = c.provide?(String(cString: mime)) else { close(fd); return }
                Clipboard.send(bytes, to: fd, timeoutMs: Clipboard.writeTimeoutMs)
            }
            sl.cancelled = { data, source in
                guard let data, let source else { return }
                let c = Unmanaged<Clipboard>.fromOpaque(data).takeUnretainedValue()
                // Only the current source; an older one may be cancelled late.
                guard c.ownedSource == source else { wl_data_source_destroy(source); return }
                wl_data_source_destroy(source)
                c.ownedSource = nil
                c.provide = nil
                if c.ownsSelection {
                    // What we know of is that source's own offer, now dead.
                    // The selection that took its place comes after this, if
                    // we are to hear of it now.
                    if let o = c.currentOffer { wl_data_offer_destroy(o) }
                    c.currentOffer = nil
                    c.selectionTypes = []
                    c.ownsSelection = false
                    c.onChange?()
                }
            }
            sl.target = { _, _, _ in }
            sl.dnd_drop_performed = { _, _ in }
            sl.dnd_finished = { _, _ in }
            sl.action = { _, _, _ in }
            return sl
        }, Unmanaged.passUnretained(self).toOpaque())
        for t in mimes + [mark] { t.withCString { wl_data_source_offer(source, $0) } }
        wl_data_device_set_selection(device, source, display.lastInputSerial)
        display.flush()
        return true
    }

    /// Leave nothing on the selection, if it is this client's.
    public func relinquish() {
        guard let source = ownedSource else { return }
        wl_data_device_set_selection(device, nil, display.lastInputSerial)
        wl_data_source_destroy(source)
        ownedSource = nil
        provide = nil
        ownsSelection = false
        display.flush()
    }
}
