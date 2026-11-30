// SPDX-License-Identifier: BSD-2-Clause
//
// The wlroots bridge: the session (display, backend, renderer, allocator,
// outputs) and an output driven by the frame clock. From ADE
// (e329b0c2^/381a0bc4, undertow Backend.swift), relicensed BSD-2-Clause by
// the owner.
//
// wlroots owns backends, buffers and the renderer; **the WindowServer owns
// the scene, the schedule and the present path.** A wlroots compositor
// normally renders when the output asks, in its `frame` handler; here the
// frame clock decides when a frame happens, and the output executes and
// reports back through `present`.
//
// Single-threaded. The event loop is serviced inside the frame clock's wait
// (`WlrootsOutput.waitUntil`), only in the slack before a deadline: ADE
// measured that *where in the frame* dispatch happens is what keeps hostile
// clients from delaying frames (ADE PHASE6 P6.5).
//
// Rules from ADE kept here: a listener's context is the object it was
// registered on, never signal data (wlroots 0.20 sends NULL, HANDOFF §2.94);
// every destroy handler frees its own listener (§2.82); listeners are freed
// before the objects they listen to (§2.35); outputs come and go (§2.114).

import CWlroots

#if canImport(Glibc)
import Glibc
#endif

package enum BackendError: Error, Equatable, CustomStringConvertible {
    case noDisplay, noBackend, noRenderer, noAllocator, noOutput, renderInitFailed, modeRejected

    package var description: String {
        switch self {
        case .noDisplay: "could not create a wl_display"
        case .noBackend: "could not create a wlroots backend"
        case .noRenderer: "could not create a wlroots renderer"
        case .noAllocator: "could not create a wlroots allocator"
        case .noOutput: "the backend produced no output"
        case .renderInitFailed: "wlr_output_init_render failed"
        case .modeRejected: "the output rejected its mode"
        }
    }
}

/// One presentation, as wlroots reported it.
private struct PresentEvent {
    var commitSeq: UInt32
    var whenNs: UInt64
    var presented: Bool
    /// Measured against display hardware (`WLR_OUTPUT_PRESENT_HW_CLOCK`).
    /// Without it, the timestamp is when the backend got round to it: on a
    /// headless output, our own commit time (see `snapToGrid`).
    var hardwareClock: Bool
}

/// Present events heard by the listener and drained by the frame clock: a
/// fixed ring, so a present event costs a few stores.
private final class OutputEvents {
    private var ring = InlineArray<16, PresentEvent>(repeating: PresentEvent(commitSeq: 0, whenNs: 0,
                                                                             presented: false, hardwareClock: false))
    private var head = 0, tail = 0, used = 0

    func push(_ e: PresentEvent) {
        guard used < ring.count else { return }   // bounded: drop, never grow
        ring[tail] = e
        tail = (tail + 1) % ring.count
        used += 1
    }

    func pop() -> PresentEvent? {
        guard used > 0 else { return nil }
        let e = ring[head]
        head = (head + 1) % ring.count
        used -= 1
        return e
    }

    func clear() { head = 0; tail = 0; used = 0 }
}

/// The WindowServer's wlroots session. Owns everything with a C lifetime and
/// tears it down in order: listeners before the objects they listen to.
package final class WlrootsSession {
    package let display: OpaquePointer
    package let eventLoop: OpaquePointer
    package let backend: UnsafeMutablePointer<wlr_backend>
    package let renderer: UnsafeMutablePointer<wlr_renderer>
    package let allocator: UnsafeMutablePointer<wlr_allocator>

    /// The renderer wlroots chose (`WLR_RENDERER` may ask for one).
    package var rendererName: String {
        if wlr_renderer_is_gles2(renderer) { return "gles2" }
        if wlr_renderer_is_pixman(renderer) { return "pixman" }
        if wlr_renderer_is_vk(renderer) { return "vulkan" }
        return "unknown"
    }

    package struct HeadlessSize: Equatable, Sendable {
        package var width, height: Int32
        package init(_ width: Int32, _ height: Int32) { self.width = width; self.height = height }
    }

    package enum Kind: Equatable, Sendable {
        /// Outputs we invent, at sizes we choose: deterministic and
        /// CPU-readable, for tests, goldens and benches.
        case headless(sizes: [HeadlessSize], refreshMilliHz: Int32)
        /// Whatever this machine is: DRM/KMS with a libseat session on metal,
        /// or a nested window inside another Wayland compositor. wlroots
        /// decides from the environment.
        case auto
    }

    package let kind: Kind

    /// Outputs the backend has announced and that still exist, in order.
    package private(set) var outputs: [UnsafeMutablePointer<wlr_output>] = []
    private var newOutputListener: UnsafeMutablePointer<tw_listener>?
    private var outputDestroyListeners: [UInt: UnsafeMutablePointer<tw_listener>] = [:]
    /// Set once the outputs found at start are configured; later arrivals
    /// are configured as they arrive.
    private var started = false

    /// **Outputs come and go while we run.** wlroots 0.20 destroys every DRM
    /// output when the session pauses (a VT switch, fast user switching) and
    /// announces new ones when it resumes; a monitor unplugged and plugged in
    /// is the same pair (ADE HANDOFF §2.114). `onOutputRemoved` runs inside
    /// the output's destroy, before wlroots finishes it: every holder lets go
    /// there. `onOutputAdded` runs once a late output is configured.
    package var onOutputRemoved: ((UnsafeMutablePointer<wlr_output>) -> Void)?
    package var onOutputAdded: ((UnsafeMutablePointer<wlr_output>) -> Void)?
    package private(set) var outputsLost = 0
    package private(set) var outputsReturned = 0

    /// Input devices announced while the backend started, before anything
    /// that handles input existed: libinput announces every device present at
    /// start from inside `wlr_backend_start` (ADE PHASE4 §5.11, a dead
    /// keyboard on the first metal boot). The seat adopts them.
    private var startupInputs: [UnsafeMutablePointer<wlr_input_device>] = []
    private var startupInputListener: UnsafeMutablePointer<tw_listener>?

    /// The libseat session, when the backend needed one (DRM). It owns the VT
    /// and the device descriptors; dropping it takes the display down.
    private var session: UnsafeMutablePointer<wlr_session>?

    package convenience init(headlessOutputs n: Int, width: Int32, height: Int32,
                             refreshMilliHz: Int32, verbose: Bool = false) throws(BackendError) {
        try self.init(.headless(sizes: Array(repeating: HeadlessSize(width, height), count: n),
                                refreshMilliHz: refreshMilliHz), verbose: verbose)
    }

    package init(_ kind: Kind, verbose: Bool = false) throws(BackendError) {
        self.kind = kind
        if verbose { tw_log_verbose() } else { tw_log_silence() }
        // Software rendering for headless only, so its buffers are
        // CPU-readable (captures, goldens) and every headless run takes one
        // path. WLR_RENDERER from the environment still wins.
        if case .headless = kind { setenv("WLR_RENDERER", "pixman", 0) }

        guard let d = wl_display_create() else { throw .noDisplay }
        display = d
        eventLoop = wl_display_get_event_loop(d)

        let b: UnsafeMutablePointer<wlr_backend>
        switch kind {
        case .headless:
            guard let hb = wlr_headless_backend_create(eventLoop) else { wl_display_destroy(d); throw .noBackend }
            b = hb
        case .auto:
            var sess: UnsafeMutablePointer<wlr_session>?
            guard let ab = wlr_backend_autocreate(eventLoop, &sess) else { wl_display_destroy(d); throw .noBackend }
            b = ab
            session = sess
        }
        backend = b
        guard let r = wlr_renderer_autocreate(b) else { wl_display_destroy(d); throw .noRenderer }
        renderer = r
        guard let a = wlr_allocator_autocreate(b, r) else { wl_display_destroy(d); throw .noAllocator }
        allocator = a

        // Listen before the backend starts, or its announcements arrive with
        // nobody listening.
        let me = Unmanaged.passUnretained(self).toOpaque()
        newOutputListener = tw_listen(&b.pointee.events.new_output, { ctx, data in
            guard let ctx, let data else { return }
            Unmanaged<WlrootsSession>.fromOpaque(ctx).takeUnretainedValue()
                .adopt(data.assumingMemoryBound(to: wlr_output.self))
        }, me)
        startupInputListener = tw_listen(&b.pointee.events.new_input, { ctx, data in
            guard let ctx, let data else { return }
            Unmanaged<WlrootsSession>.fromOpaque(ctx).takeUnretainedValue()
                .startupInputs.append(data.assumingMemoryBound(to: wlr_input_device.self))
        }, me)

        // Every stored property is set: from here a throw runs deinit, which
        // unhooks the listeners and then destroys the display. Destroying it
        // here as well asserted in wlr_backend_finish (ADE, 2026-10-02).
        guard wlr_backend_start(b) else { throw .noBackend }
        if case .headless(let sizes, _) = kind {
            for sz in sizes { _ = wlr_headless_add_output(b, UInt32(sz.width), UInt32(sz.height)) }
        } else {
            // DRM enumerates connectors and a nested backend round-trips to
            // its host: give the loop a moment to deliver them.
            for _ in 0..<50 where outputs.isEmpty {
                wl_display_flush_clients(display)
                _ = wl_event_loop_dispatch(eventLoop, 20)
            }
        }
        guard !outputs.isEmpty else { throw .noOutput }
        for (index, out) in outputs.enumerated() { try configure(out, index: index) }
        started = true
    }

    /// A renderer, a mode and a global, for an output found at start or one
    /// that arrives later.
    private func configure(_ out: UnsafeMutablePointer<wlr_output>, index: Int,
                           size: HeadlessSize? = nil) throws(BackendError) {
        guard wlr_output_init_render(out, allocator, renderer) else { throw .renderInitFailed }
        var state = wlr_output_state()
        wlr_output_state_init(&state)
        wlr_output_state_set_enabled(&state, true)
        switch kind {
        case .headless(let sizes, let hz):
            let sz = size ?? sizes[min(index, sizes.count - 1)]
            wlr_output_state_set_custom_mode(&state, sz.width, sz.height, hz)
        case .auto:
            // The display's own preferred mode: a panel has a native size and
            // rate, and a custom mode asks it to scale. A connector with no
            // modes still gets enabled.
            if let mode = wlr_output_preferred_mode(out) { wlr_output_state_set_mode(&state, mode) }
        }
        let ok = wlr_output_commit_state(out, &state)
        wlr_output_state_finish(&state)
        guard ok else { throw .modeRejected }
        // Without the global, clients see no wl_output at all: screencopy and
        // per-output scale break while ordinary windows never notice.
        wlr_output_create_global(out, display)
    }

    private func adopt(_ out: UnsafeMutablePointer<wlr_output>) {
        outputs.append(out)
        outputDestroyListeners[UInt(bitPattern: out)] = tw_listen(&out.pointee.events.destroy, { ctx, data in
            guard let ctx, let data else { return }
            Unmanaged<WlrootsSession>.fromOpaque(ctx).takeUnretainedValue()
                .lose(data.assumingMemoryBound(to: wlr_output.self))
        }, Unmanaged.passUnretained(self).toOpaque())
        guard started else { return }
        // The stand-in VT's way back: the same name and size as before, as a
        // DRM connector has when its session resumes.
        var size: HeadlessSize? = nil
        if !standInReturning.isEmpty {
            let r = standInReturning.removeFirst()
            r.name.withCString { wlr_output_set_name(out, $0) }
            size = r.size
        }
        do {
            try configure(out, index: outputs.count - 1, size: size)
        } catch {
            ServerLog.say("output \(String(cString: out.pointee.name)) arrived and could not be configured: \(error)")
            return
        }
        outputsReturned &+= 1
        onOutputAdded?(out)
    }

    /// Inside wlroots' destroy signal, which lets a listener remove itself.
    private func lose(_ out: UnsafeMutablePointer<wlr_output>) {
        outputsLost &+= 1
        onOutputRemoved?(out)
        outputs.removeAll { $0 == out }
        if let l = outputDestroyListeners.removeValue(forKey: UInt(bitPattern: out)) { tw_listener_free(l) }
    }

    // MARK: - The stand-in VT (headless tests of a session pause)

    private var standInAway: [(name: String, size: HeadlessSize)] = []
    private var standInReturning: [(name: String, size: HeadlessSize)] = []

    /// Do to the headless outputs what wlroots does to DRM outputs when the
    /// VT is switched away: destroy them all. False on a real backend, which
    /// has a real VT, or when already away.
    @discardableResult
    package func standInVTAway() -> Bool {
        guard case .headless = kind, standInAway.isEmpty else { return false }
        standInAway = outputs.map { (String(cString: $0.pointee.name), HeadlessSize($0.pointee.width, $0.pointee.height)) }
        ServerLog.say("stand-in VT: away; every output destroyed, as DRM's are")
        for o in outputs { wlr_output_destroy(o) }
        return true
    }

    /// Announce them again, by the same names and sizes.
    @discardableResult
    package func standInVTBack() -> Bool {
        guard case .headless = kind, !standInAway.isEmpty else { return false }
        ServerLog.say("stand-in VT: back; the outputs announced again")
        standInReturning = standInAway
        standInAway = []
        for r in standInReturning { _ = wlr_headless_add_output(backend, UInt32(r.size.width), UInt32(r.size.height)) }
        return true
    }

    /// The devices announced before the seat existed, handed over once; from
    /// then on the seat's own `new_input` listener sees every device.
    package func takeStartupInputs() -> [UnsafeMutablePointer<wlr_input_device>] {
        tw_listener_free(startupInputListener)
        startupInputListener = nil
        defer { startupInputs = [] }
        return startupInputs
    }

    deinit {
        tw_listener_free(startupInputListener)
        tw_listener_free(newOutputListener)
        for l in outputDestroyListeners.values { tw_listener_free(l) }
        outputDestroyListeners = [:]
        wl_display_destroy(display)
    }

    /// Switch to virtual terminal `vt`. False without a session (headless or
    /// nested), so the key is left to the client there.
    @discardableResult
    package func changeVT(_ vt: UInt32) -> Bool {
        guard let session else { return false }
        return wlr_session_change_vt(session, vt)
    }

    package func output(named name: String) -> UnsafeMutablePointer<wlr_output>? {
        // Compared as C strings: no String made per output (the commit path
        // asks this for every window).
        name.withCString { n in outputs.first { strcmp($0.pointee.name, n) == 0 } }
    }

    /// Dispatch pending events without blocking.
    package func dispatchPending() { dispatch(timeoutMs: 0) }

    /// Dispatch, blocking at most `timeoutMs` (-1: indefinitely), and send
    /// what handling them queued for clients (the answers, the input) at
    /// once. Left for the end of the next frame, each round trip with a
    /// client could cost a whole frame, and a menu takes several to open
    /// (PHASE4 S2.8).
    package func dispatch(timeoutMs: Int32) {
        wl_event_loop_dispatch(eventLoop, timeoutMs)
        wl_display_flush_clients(display)
    }
}

/// A `wlr_output`, driven by the frame clock. A class: it owns C listeners
/// whose context pointer must stay stable.
package final class WlrootsOutput: Output {
    /// The wlroots output while it exists. **Nil while the VT is away** (or
    /// the monitor unplugged): this object, which the scene, the clock and the
    /// loop all hold, draws nothing and waits for one of the same name to come
    /// back (`attach`).
    private var output: UnsafeMutablePointer<wlr_output>?
    /// The connector's name, which outlives any one `wlr_output` for it.
    package let name: String
    private var lastWidth: Int32, lastHeight: Int32
    private let session: WlrootsSession
    private let events = OutputEvents()
    private var presentListener: UnsafeMutablePointer<tw_listener>?
    /// wlroots asking for a frame: screencopy waits on one, and with present
    /// on damage a static screen would otherwise never send it.
    private var needsFrameListener: UnsafeMutablePointer<tw_listener>?

    /// commit_seq → the vblank that commit aimed at and when it returned, so
    /// a present event can be judged. Fixed, like every ring here.
    private struct Pending { var seq: UInt32 = 0; var target: UInt64 = 0; var committed: UInt64 = 0 }
    private var targets = InlineArray<16, Pending>(repeating: Pending())
    private var targetSlot = 0
    /// Refused commits not yet reported by `pollFlip`, as their targets.
    private var refused = InlineArray<16, UInt64>(repeating: 0)
    private var refusedHead = 0, refusedPending = 0

    package private(set) var commitsMade = 0
    package private(set) var commitsRefused = 0
    /// Present events heard more than 1 ms, or half a period, after the flip
    /// they report, and the worst delay (hardware clock only). wlroots keeps
    /// an output "flip pending" until the event is read, so a late delivery
    /// refuses the next commit however early it comes (ADE PHASE4 §5.13).
    package private(set) var deliveries = 0
    package private(set) var deliveriesLate1ms = 0
    package private(set) var deliveriesLateHalfPeriod = 0
    package private(set) var deliveryWorstNs: UInt64 = 0

    package private(set) var periodHintNs: UInt64
    /// The scene to draw. Nil draws a test pattern, which proves buffers are
    /// allocated, rendered, committed and presented.
    package var scene: SurfaceScene?
    /// The desktop behind everything: Jaguar's default blue until the
    /// Finder's desktop layer covers it (Phase 4).
    package var background = wlr_render_color(r: 0.24, g: 0.40, b: 0.63, a: 1.0)
    private var patternColour: Float = 0
    /// Anchor of the nominal grid used when the backend has no hardware
    /// clock, set from the first present event.
    private var gridEpoch: UInt64 = 0
    /// Whether any present event carried a hardware timestamp: reported, so
    /// a bench never claims a cadence the backend cannot measure.
    package private(set) var sawHardwareClock = false
    /// Off while the displays sleep: nothing drawn or committed.
    package private(set) var asleep = false
    /// What each swapchain buffer lacks of the newest frame (buffer age), so
    /// a frame redraws only what changed since that buffer was last shown.
    private let damageRing: UnsafeMutablePointer<wlr_damage_ring>
    /// This frame's region to redraw in the buffer it draws into.
    private let bufferDamage: UnsafeMutablePointer<pixman_region32_t>
    /// Keep the last committed buffer for `capturePresentedRGB` (tests and
    /// diagnostics: what damage-limited drawing actually left on screen).
    /// Off by default: it holds one more swapchain buffer.
    package var keepPresented = false {
        didSet { if !keepPresented { releasePresented() } }
    }
    private var drawn: UnsafeMutablePointer<wlr_buffer>?
    private var presented: UnsafeMutablePointer<wlr_buffer>?

    package init(_ output: UnsafeMutablePointer<wlr_output>, session: WlrootsSession) {
        damageRing = .allocate(capacity: 1)
        wlr_damage_ring_init(damageRing)
        bufferDamage = .allocate(capacity: 1)
        pixman_region32_init(bufferDamage)
        self.output = output
        name = String(cString: output.pointee.name)
        lastWidth = output.pointee.width
        lastHeight = output.pointee.height
        self.session = session
        // wlroots reports mHz; an output with no mode reports 0, and 60 Hz is
        // the honest guess. The predictor measures the truth anyway.
        let mHz = output.pointee.refresh
        periodHintNs = mHz > 0 ? UInt64(1_000_000_000_000 / Int64(mHz)) : 16_666_666
        listen(to: output)
    }

    deinit {
        releasePresented()
        tw_listener_free(presentListener)
        tw_listener_free(needsFrameListener)
        wlr_damage_ring_finish(damageRing)
        damageRing.deallocate()
        pixman_region32_fini(bufferDamage)
        bufferDamage.deallocate()
    }

    package func isBound(to o: UnsafeMutablePointer<wlr_output>) -> Bool { output == o }
    package var attached: Bool { output != nil }
    package var width: Int32 { output?.pointee.width ?? lastWidth }
    package var height: Int32 { output?.pointee.height ?? lastHeight }

    /// Its output is being destroyed (inside wlroots' destroy signal): let go
    /// of it, and of flips it will never report.
    package func detach() {
        tw_listener_free(presentListener)
        presentListener = nil
        tw_listener_free(needsFrameListener)
        needsFrameListener = nil
        output = nil
        refusedPending = 0
        events.clear()
    }

    /// One of the same name is back: draw on it. If the displays were asleep
    /// when it went, it goes back to sleep.
    package func attach(_ o: UnsafeMutablePointer<wlr_output>) {
        output = o
        lastWidth = o.pointee.width
        lastHeight = o.pointee.height
        gridEpoch = 0
        listen(to: o)
        scene?.invalidate()
        refreshPeriod()
        if asleep { asleep = false; setAsleep(true) }
    }

    private func listen(to output: UnsafeMutablePointer<wlr_output>) {
        let me = Unmanaged.passUnretained(self).toOpaque()
        needsFrameListener = tw_listen(&output.pointee.events.needs_frame, { ctx, _ in
            guard let ctx else { return }
            Unmanaged<WlrootsOutput>.fromOpaque(ctx).takeUnretainedValue().scene?.invalidate()
        }, me)
        presentListener = tw_listen(&output.pointee.events.present, { ctx, data in
            guard let ctx, let data else { return }
            let o = Unmanaged<WlrootsOutput>.fromOpaque(ctx).takeUnretainedValue()
            let ev = data.assumingMemoryBound(to: wlr_output_event_present.self)
            let whenNs = UInt64(ev.pointee.when.tv_sec) &* 1_000_000_000 &+ UInt64(ev.pointee.when.tv_nsec)
            let hw = ev.pointee.flags & UInt32(WLR_OUTPUT_PRESENT_HW_CLOCK.rawValue) != 0
            o.events.push(PresentEvent(commitSeq: ev.pointee.commit_seq, whenNs: whenNs,
                                       presented: ev.pointee.presented, hardwareClock: hw))
            if hw { o.noteDelivery(Mono.since(whenNs, Mono.now())) }
        }, me)
    }

    private func noteDelivery(_ ns: UInt64) {
        deliveries &+= 1
        if ns > 1_000_000 { deliveriesLate1ms &+= 1 }
        if ns > periodHintNs / 2 { deliveriesLateHalfPeriod &+= 1 }
        if ns > deliveryWorstNs { deliveryWorstNs = ns }
    }

    /// Read the refresh rate again after a mode change; whether it changed.
    @discardableResult
    package func refreshPeriod() -> Bool {
        guard let output else { return false }
        let mHz = output.pointee.refresh
        let p = mHz > 0 ? UInt64(1_000_000_000_000 / Int64(mHz)) : periodHintNs
        defer { periodHintNs = p }
        return p != periodHintNs
    }

    /// Turn the output off (the CRTC, on metal) or on again.
    package func setAsleep(_ on: Bool) {
        guard on != asleep else { return }
        var state = wlr_output_state()
        wlr_output_state_init(&state)
        defer { wlr_output_state_finish(&state) }
        wlr_output_state_set_enabled(&state, !on)
        if let output, !wlr_output_commit_state(output, &state) {
            ServerLog.say("\(name): could not turn \(on ? "off" : "on")")
        }
        asleep = on
        if !on { scene?.invalidate() }
    }

    /// Which backend this output landed on. Not `Kind`, which is what was
    /// asked for: a nested output passes through the *host's* vblank
    /// timestamps, so its hardware clock is real and its numbers mean nothing
    /// for this compositor (ADE HANDOFF §2.48).
    package var backendName: String {
        guard let output else { return "gone" }
        if wlr_output_is_drm(output) { return "drm" }
        if wlr_output_is_wl(output) { return "nested-wayland" }
        if wlr_output_is_headless(output) { return "headless" }
        return "unknown"
    }

    // MARK: - Output

    /// Render and commit a frame, and return: `present` reports back later.
    ///
    /// With a scene, only what changed is redrawn: the scene's damage goes
    /// into the damage ring, and the ring says what the buffer about to be
    /// drawn into lacks (its age). On a software renderer this is most of a
    /// frame's cost: a full 1024 × 768 redraw took 2 ms in pixman on FreeBSD,
    /// and its occasional 4–6 ms spikes made frames miss (P2.13).
    package func submit(target: UInt64, at now: UInt64) {
        guard !asleep, let output else { return }
        var state = wlr_output_state()
        wlr_output_state_init(&state)
        defer { wlr_output_state_finish(&state) }
        if let scene {
            guard drawDamaged(scene, on: output, into: &state) else { return }
        } else {
            guard let pass = wlr_output_begin_render_pass(output, &state, nil) else { return }
            patternColour += 0.013
            if patternColour > 1 { patternColour -= 1 }
            var opts = wlr_render_rect_options()
            opts.box = wlr_box(x: 0, y: 0, width: output.pointee.width, height: output.pointee.height)
            opts.color = wlr_render_color(r: patternColour, g: 0.25, b: 1 - patternColour, a: 1)
            opts.blend_mode = WLR_RENDER_BLEND_MODE_NONE
            wlr_render_pass_add_rect(pass, &opts)
            _ = wlr_render_pass_submit(pass)
        }

        guard wlr_output_commit_state(output, &state) else {
            // Refused: on DRM most often "a page-flip is already pending". No
            // present event will come, so the loop is told here, and the next
            // frame draws whether or not anything changed.
            commitsRefused &+= 1
            if let d = drawn { wlr_buffer_unlock(d); drawn = nil }
            scene?.invalidate()
            wlr_damage_ring_add_whole(damageRing)
            if refusedPending < refused.count {
                refused[(refusedHead &+ refusedPending) % refused.count] = target
                refusedPending &+= 1
            }
            return
        }
        commitsMade &+= 1
        if let d = drawn {
            if let p = presented { wlr_buffer_unlock(p) }
            presented = d; drawn = nil
        }
        targets[targetSlot] = Pending(seq: output.pointee.commit_seq, target: target, committed: Mono.now())
        targetSlot = (targetSlot &+ 1) % targets.count
    }

    /// Draw `scene` into the output's next swapchain buffer, clipped to what
    /// that buffer lacks, and put the buffer in `state`. False if there is
    /// no buffer to draw into.
    private func drawDamaged(_ scene: SurfaceScene, on output: UnsafeMutablePointer<wlr_output>,
                             into state: inout wlr_output_state) -> Bool {
        let damage = scene.damage
        if scene.damageWhole { wlr_damage_ring_add_whole(damageRing) } else { wlr_damage_ring_add(damageRing, damage) }
        guard wlr_output_configure_primary_swapchain(output, &state, &output.pointee.swapchain),
              let swapchain = output.pointee.swapchain, let buffer = wlr_swapchain_acquire(swapchain) else {
            wlr_damage_ring_add_whole(damageRing)
            return false
        }
        defer { wlr_buffer_unlock(buffer) }
        wlr_damage_ring_rotate_buffer(damageRing, buffer, bufferDamage)
        guard let pass = wlr_renderer_begin_buffer_pass(output.pointee.renderer, buffer, nil) else {
            wlr_damage_ring_add_whole(damageRing)
            return false
        }
        scene.render(into: pass, background: background, clip: bufferDamage)
        scene.markPresented(on: output)
        _ = wlr_render_pass_submit(pass)
        wlr_output_state_set_buffer(&state, buffer)
        if keepPresented { drawn = wlr_buffer_lock(buffer) }
        // No damage set means the whole buffer, which a whole frame is.
        if !scene.damageWhole { wlr_output_state_set_damage(&state, damage) }
        return true
    }

    /// **No dispatch here.** This runs after the deadline, between waking and
    /// compositing: the worst place to service clients. Present events were
    /// collected in `waitUntil`; this only drains them.
    package func pollFlip() -> Flip? {
        if refusedPending > 0 {
            let target = refused[refusedHead]
            refusedHead = (refusedHead &+ 1) % refused.count
            refusedPending &-= 1
            return Flip(target: target, vblank: target, done: Mono.now(), missed: true, refused: true)
        }
        guard let e = events.pop() else { return nil }
        if e.hardwareClock { sawHardwareClock = true }
        // `done` is when the commit returned, not when the frame lit up: the
        // present time made every on-time frame on DRM report the whole margin
        // as commit latency, and the margin ratcheted to its ceiling (ADE
        // PHASE4 §5.11).
        var target = e.whenNs, done = e.whenNs
        for i in targets.indices where targets[i].seq == e.commitSeq {
            target = targets[i].target; done = targets[i].committed
        }
        let vblank = snapToGrid(e)
        // **Late means a later vblank, not a later nanosecond** (ADE PHASE4
        // §5.12): a hardware timestamp lands a few µs either side of the
        // estimate, and calling those late doubled the margin for nothing.
        let late = periodHintNs > 0 ? vblank > target &+ periodHintNs / 2 : vblank > target
        return Flip(target: target, vblank: vblank, done: done, missed: e.presented && late)
    }

    /// Give a backend with no hardware clock an honest vblank grid. A headless
    /// output presents on commit, so its timestamp is our own commit time;
    /// fed back, the predictor ratchets faster every frame (ADE measured 16.7
    /// to 11.9 ms in 120 frames). Hardware timestamps pass through; the rest
    /// snap to the nominal grid.
    private func snapToGrid(_ e: PresentEvent) -> UInt64 {
        guard !e.hardwareClock, periodHintNs > 0 else { return e.whenNs }
        if gridEpoch == 0 { gridEpoch = e.whenNs; return e.whenNs }
        guard e.whenNs > gridEpoch else { return gridEpoch }
        let k = (Mono.since(gridEpoch, e.whenNs) &+ periodHintNs / 2) / periodHintNs
        return gridEpoch &+ k &* periodHintNs
    }

    /// Wait for the deadline **while servicing wlroots**. Without this the
    /// event loop would sit unserviced for the whole period: no present event
    /// would arrive and the predictor would never get a sample.
    package func waitUntil(deadlineNs: UInt64) {
        // Stop servicing clients this long before the deadline and just
        // sleep: a dispatch pass is bounded by what clients sent, not by the
        // time left, so the last pass could overrun into the frame.
        let reserveNs: UInt64 = 500_000
        while true {
            let now = Mono.now()
            guard now < deadlineNs else { return }
            let remainingNs = deadlineNs &- now
            if remainingNs <= reserveNs {
                Mono.sleep(untilNs: deadlineNs)
                return
            }
            session.dispatchPending()
            if Mono.now() >= deadlineNs &- reserveNs { continue }
            // Nothing pending: block for the remainder, and wake before the
            // reserve, never after. The loop's timeout is whole milliseconds,
            // and FreeBSD may fire a timer up to 5% late
            // (`kern.timecounter.alloweddeviation`): round down, leave a
            // sixteenth for the slop, and finish with the precise sleep
            // (ADE PHASE4 §5.13: 1.4 ms of wake lateness down to 50 µs).
            let slopNs = remainingNs / 16
            let ms = (remainingNs &- reserveNs &- min(slopNs, remainingNs &- reserveNs)) / 1_000_000
            if ms == 0 {
                Mono.sleep(untilNs: deadlineNs &- reserveNs)
                continue
            }
            session.dispatch(timeoutMs: Int32(min(ms, 1000)))
        }
    }

    // MARK: - Capture

    /// Render one frame from a fresh latch and return it as packed RGB rows
    /// (`width * height * 3` bytes), or nil with the reason logged. It draws
    /// into the output's own swapchain buffer, the one it would present: a
    /// buffer of our own has to be in the renderer's format set, and
    /// guessing is not asking. Any renderer: the pixels are read back
    /// through a texture when the buffer isn't CPU-readable (GLES, Vulkan).
    ///
    /// The fresh latch is the scene's frame-to-frame comparison too, so the
    /// next real frame is drawn whole: otherwise what changed between the
    /// last frame and the capture would never reach the screen.
    package func captureRGB() -> (width: Int, height: Int, rgb: [UInt8])? {
        guard let output else { ServerLog.say("capture: the output is gone"); return nil }
        var state = wlr_output_state()
        wlr_output_state_init(&state)
        defer { wlr_output_state_finish(&state) }
        guard let pass = wlr_output_begin_render_pass(output, &state, nil) else {
            ServerLog.say("capture: the output refused a render pass")
            return nil
        }
        if let scene {
            // Latch now: the last frame's textures may belong to buffers a
            // client has replaced since (ADE HANDOFF §2.79).
            let now = Mono.now()
            _ = scene.latchAndComposite(now: now, target: now)
            scene.render(into: pass, background: background)
            scene.invalidate()
            wlr_damage_ring_add_whole(damageRing)
        }
        guard wlr_render_pass_submit(pass), let buffer = state.buffer else {
            ServerLog.say("capture: the render pass failed")
            return nil
        }
        return readRGB(buffer, on: output)
    }

    /// The last buffer this output committed, as packed RGB rows: what
    /// damage-limited drawing left on screen. Needs `keepPresented`.
    package func capturePresentedRGB() -> (width: Int, height: Int, rgb: [UInt8])? {
        guard let output, let presented else { return nil }
        return readRGB(presented, on: output)
    }

    /// The scene as last latched, drawn whole into a buffer of its own,
    /// without touching the latch or the damage: what the presented buffer
    /// must equal.
    package func renderWholeRGB() -> (width: Int, height: Int, rgb: [UInt8])? {
        guard let output, let scene, let swapchain = output.pointee.swapchain,
              let buffer = wlr_allocator_create_buffer(output.pointee.allocator, swapchain.pointee.width,
                                                       swapchain.pointee.height, &swapchain.pointee.format)
        else { return nil }
        defer { wlr_buffer_drop(buffer) }
        guard let pass = wlr_renderer_begin_buffer_pass(output.pointee.renderer, buffer, nil) else { return nil }
        scene.render(into: pass, background: background)
        guard wlr_render_pass_submit(pass) else { return nil }
        return readRGB(buffer, on: output)
    }

    private func readRGB(_ buffer: UnsafeMutablePointer<wlr_buffer>,
                         on output: UnsafeMutablePointer<wlr_output>) -> (width: Int, height: Int, rgb: [UInt8])? {
        Self.readRGB(buffer, renderer: output.pointee.renderer)
    }

    /// Read `buffer` as packed RGB: directly when it is CPU-readable
    /// (pixman), otherwise through a texture (GLES, Vulkan).
    package static func readRGB(_ buffer: UnsafeMutablePointer<wlr_buffer>,
                                renderer: UnsafeMutablePointer<wlr_renderer>) -> (width: Int, height: Int, rgb: [UInt8])? {
        let w = Int(buffer.pointee.width), h = Int(buffer.pointee.height)
        var data: UnsafeMutableRawPointer?
        var fmt: UInt32 = 0
        var stride = 0
        if wlr_buffer_begin_data_ptr_access(buffer, UInt32(WLR_BUFFER_DATA_PTR_ACCESS_READ.rawValue),
                                            &data, &fmt, &stride) {
            defer { wlr_buffer_end_data_ptr_access(buffer) }
            guard let src = data else { return nil }
            return (w, h, Self.packRGB(src.assumingMemoryBound(to: UInt8.self), width: w, height: h, stride: stride))
        }
        guard let texture = wlr_texture_from_buffer(renderer, buffer) else {
            ServerLog.say("capture: the buffer is neither CPU-readable nor a texture")
            return nil
        }
        defer { wlr_texture_destroy(texture) }
        var bgrx = [UInt8](repeating: 0, count: w * h * 4)
        let ok = bgrx.withUnsafeMutableBytes { raw in
            var opts = wlr_texture_read_pixels_options(data: raw.baseAddress, format: Self.drmXRGB8888,
                                                       stride: UInt32(w * 4), dst_x: 0, dst_y: 0, src_box: wlr_box())
            return wlr_texture_read_pixels(texture, &opts)
        }
        guard ok else { ServerLog.say("capture: the renderer could not read the pixels back"); return nil }
        return bgrx.withUnsafeBufferPointer { (w, h, Self.packRGB($0.baseAddress!, width: w, height: h, stride: w * 4)) }
    }

    /// DRM_FORMAT_XRGB8888 ('XR24').
    private static let drmXRGB8888: UInt32 = 0x3432_5258

    /// XRGB/ARGB8888 little-endian rows (B, G, R, X in memory) → packed RGB.
    private static func packRGB(_ base: UnsafePointer<UInt8>, width w: Int, height h: Int, stride: Int) -> [UInt8] {
        [UInt8](unsafeUninitializedCapacity: w * h * 3) { out, n in
            var k = 0
            for row in 0..<h {
                let line = base + row * stride
                for col in 0..<w {
                    let p = line + col * 4
                    out[k] = p[2]; out[k + 1] = p[1]; out[k + 2] = p[0]
                    k += 3
                }
            }
            n = k
        }
    }

    private func releasePresented() {
        if let d = drawn { wlr_buffer_unlock(d); drawn = nil }
        if let p = presented { wlr_buffer_unlock(p); presented = nil }
    }
}
