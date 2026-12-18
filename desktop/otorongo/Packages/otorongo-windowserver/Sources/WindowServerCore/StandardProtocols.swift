// SPDX-License-Identifier: BSD-2-Clause
//
// The rest of the standard protocols (PHASE2 P2.7): pointer constraints and
// relative pointer, explicit sync, output management, text input and input
// method, idle notify and idle inhibit, and the foreign-toplevel lists the
// shell reads. From ADE (e329b0c2^/381a0bc4, undertow PointerConstraints,
// ExplicitSync, OutputManagement, TextInput and DisplaySleep), relicensed
// BSD-2-Clause by the owner. Changed from ADE: no displays.ini or
// energy.ini (preferences domains arrive with System Preferences), and the
// displays do not sleep yet; idle state is reported, not acted on.
//
// Rules kept: a listener's context is the object it is about, because
// wlroots 0.20 emits several of these signals with NULL data (ADE §2.94);
// every destroy handler takes its listeners off before wlroots finishes
// (§2.82); a global with nothing behind it is not offered (§2.58).

import CWlroots
import CPixman

#if canImport(Glibc)
import Glibc
#endif

// MARK: - Pointer constraints and relative pointer

@safe // holds compositor-owned pointers only while its destroy listener keeps it registered, and frees its own listeners in deinit; pointer members stay unsafe-typed, so each dereference is marked `unsafe`
final class ConstraintEntry {
    let constraint: UnsafeMutablePointer<wlr_pointer_constraint_v1>
    var listeners: [UnsafeMutablePointer<tw_listener>?] = unsafe []
    weak var owner: PointerConstraints?
    init(_ c: UnsafeMutablePointer<wlr_pointer_constraint_v1>) { unsafe constraint = unsafe c }
    deinit { for unsafe l in unsafe listeners { unsafe tw_listener_free(l) } }
}

/// A game or Blender locks the pointer (only deltas arrive) or confines it
/// to a region. A constraint is in force while its surface has the pointer
/// and belongs to the active window, and only once the pointer is inside
/// its region (sway's rules): a lock must not survive ⌘-Tab.
@safe // holds compositor-owned pointers only while its destroy listener keeps it registered, and frees its own listeners in deinit; pointer members stay unsafe-typed, so each dereference is marked `unsafe`
package final class PointerConstraints {
    private unowned let compositor: Compositor
    private let seat: UnsafeMutablePointer<wlr_seat>
    private let relative: UnsafeMutablePointer<wlr_relative_pointer_manager_v1>
    private let manager: UnsafeMutablePointer<wlr_pointer_constraints_v1>
    private var entries: [ConstraintEntry] = []
    private var listener: UnsafeMutablePointer<tw_listener>?
    package private(set) var active: UnsafeMutablePointer<wlr_pointer_constraint_v1>?
    package private(set) var locks = 0, confines = 0, held = 0, relativeSent = 0

    init?(compositor: Compositor, seat: UnsafeMutablePointer<wlr_seat>) {
        let display = unsafe compositor.session.display
        guard let r = unsafe wlr_relative_pointer_manager_v1_create(display),
              let m = unsafe wlr_pointer_constraints_v1_create(display) else { return nil }
        self.compositor = compositor
        unsafe self.seat = unsafe seat
        unsafe relative = unsafe r
        unsafe manager = unsafe m
        unsafe listener = unsafe tw_listen(&m.pointee.events.new_constraint, { ctx, data in
            guard let ctx = unsafe ctx, let data = unsafe data else { return }
            unsafe Unmanaged<PointerConstraints>.fromOpaque(ctx).takeUnretainedValue()
                .newConstraint(data.assumingMemoryBound(to: wlr_pointer_constraint_v1.self))
        }, unsafe Unmanaged.passUnretained(self).toOpaque())
    }

    deinit { unsafe tw_listener_free(listener) }

    private func newConstraint(_ c: UnsafeMutablePointer<wlr_pointer_constraint_v1>) {
        let e = unsafe ConstraintEntry(c)
        e.owner = self
        let ctx = unsafe Unmanaged.passUnretained(e).toOpaque()
        // The region is double-buffered: it is empty until the surface commits
        // (§2.83), so it is checked again when it changes.
        unsafe e.listeners.append(tw_listen(&c.pointee.events.set_region, { ctx, _ in
            guard let ctx = unsafe ctx else { return }
            unsafe Unmanaged<ConstraintEntry>.fromOpaque(ctx).takeUnretainedValue().owner?.refresh()
        }, unsafe ctx))
        unsafe e.listeners.append(tw_listen(&c.pointee.events.destroy, { ctx, _ in
            guard let ctx = unsafe ctx else { return }
            let e = unsafe Unmanaged<ConstraintEntry>.fromOpaque(ctx).takeUnretainedValue()
            e.owner?.gone(e)
        }, unsafe ctx))
        entries.append(e)
        refresh()
    }

    private func gone(_ e: ConstraintEntry) {
        if unsafe active == e.constraint { unsafe active = nil }
        entries.removeAll { $0 === e }
    }

    /// Every relative motion, as a delta, to whoever has the pointer, even
    /// at the edge of the display.
    func sendRelative(dx: Double, dy: Double, unaccelDX: Double, unaccelDY: Double, timeMsec: UInt32) {
        unsafe wlr_relative_pointer_manager_v1_send_relative_motion(relative, seat, UInt64(timeMsec) &* 1000,
                                                             dx, dy, unaccelDX, unaccelDY)
        relativeSent += 1
    }

    /// Where a motion toward (x, y) goes; nil when it goes nowhere (locked).
    func constrain(fromX: Double, fromY: Double, toX x: Double, toY y: Double) -> (Double, Double)? {
        guard let c = unsafe active else { return (x, y) }
        let ps = unsafe seat.pointee.pointer_state
        guard unsafe ps.focused_surface == c.pointee.surface else { return (x, y) }
        let ox = unsafe fromX - ps.sx, oy = unsafe fromY - ps.sy
        if unsafe c.pointee.type == WLR_POINTER_CONSTRAINT_V1_LOCKED { held += 1; return nil }
        let lx = x - ox, ly = y - oy
        if unsafe contains(c, lx, ly) { return (x, y) }
        var n: Int32 = 0
        guard let boxes = unsafe pixman_region32_rectangles(&c.pointee.region, &n), n > 0 else { held += 1; return (fromX, fromY) }
        var best = (fromX - ox, fromY - oy), bestD = Double.infinity
        for i in 0..<Int(n) {
            let b = unsafe boxes[i]
            let cx = min(max(lx, Double(b.x1)), Double(b.x2) - 1), cy = min(max(ly, Double(b.y1)), Double(b.y2) - 1)
            let d = (cx - lx) * (cx - lx) + (cy - ly) * (cy - ly)
            if d < bestD { bestD = d; best = (cx, cy) }
        }
        held += 1
        return (ox + best.0, oy + best.1)
    }

    /// Bring the constraint in force up to date: after a motion, a focus
    /// change, a new constraint or a new region.
    func refresh() {
        let ps = unsafe seat.pointee.pointer_state
        var want: UnsafeMutablePointer<wlr_pointer_constraint_v1>?
        if let s = unsafe ps.focused_surface, let t = compositor.seat?.focused, unsafe wlr_surface_get_root_surface(s) == t.surface,
           let c = unsafe wlr_pointer_constraints_v1_constraint_for_surface(manager, s, seat),
           unsafe c == active || contains(c, ps.sx, ps.sy) {
            unsafe want = unsafe c
        }
        guard unsafe want != active else { return }
        if let a = unsafe active { unsafe active = nil; unsafe wlr_pointer_constraint_v1_send_deactivated(a) }
        if let w = unsafe want {
            unsafe active = unsafe w
            if unsafe w.pointee.type == WLR_POINTER_CONSTRAINT_V1_LOCKED { locks += 1 } else { confines += 1 }
            unsafe wlr_pointer_constraint_v1_send_activated(w)
        }
    }

    private func contains(_ c: UnsafeMutablePointer<wlr_pointer_constraint_v1>, _ x: Double, _ y: Double) -> Bool {
        unsafe pixman_region32_contains_point(&c.pointee.region, Int32(floor(x)), Int32(floor(y)), nil) != 0
    }
}

// MARK: - Explicit sync

@safe // holds compositor-owned pointers only while its destroy listener keeps it registered, and frees its own listeners in deinit; pointer members stay unsafe-typed, so each dereference is marked `unsafe`
final class SyncSurface {
    let surface: UnsafeMutablePointer<wlr_surface>
    var listeners: [UnsafeMutablePointer<tw_listener>?] = unsafe []
    weak var owner: ExplicitSync?
    init(_ s: UnsafeMutablePointer<wlr_surface>) { unsafe surface = unsafe s }
    deinit { for unsafe l in unsafe listeners { unsafe tw_listener_free(l) } }
}

/// linux-drm-syncobj-v1. Offered only when the renderer takes timeline
/// waits and the backend's commits take timelines (pixman does neither,
/// so a headless run offers none, §2.87). The scene waits on each buffer's
/// acquire point; each new buffer's release point is armed here, or a
/// Vulkan client stalls waiting for a release that never comes.
@safe // holds compositor-owned pointers only while its destroy listener keeps it registered, and frees its own listeners in deinit; pointer members stay unsafe-typed, so each dereference is marked `unsafe`
package final class ExplicitSync {
    private var listener: UnsafeMutablePointer<tw_listener>?
    private var surfaces: [UnsafeMutableRawPointer: SyncSurface] = unsafe [:]
    package private(set) var releasesArmed = 0

    init?(display: OpaquePointer, compositor comp: UnsafeMutablePointer<wlr_compositor>,
          renderer: UnsafeMutablePointer<wlr_renderer>, backend: UnsafeMutablePointer<wlr_backend>) {
        guard unsafe renderer.pointee.features.timeline, unsafe backend.pointee.features.timeline else { return nil }
        let fd = unsafe wlr_renderer_get_drm_fd(renderer)
        guard fd >= 0, unsafe wlr_linux_drm_syncobj_manager_v1_create(display, 1, fd) != nil else { return nil }
        unsafe listener = unsafe tw_listen(&comp.pointee.events.new_surface, { ctx, data in
            guard let ctx = unsafe ctx, let data = unsafe data else { return }
            unsafe Unmanaged<ExplicitSync>.fromOpaque(ctx).takeUnretainedValue().track(data.assumingMemoryBound(to: wlr_surface.self))
        }, unsafe Unmanaged.passUnretained(self).toOpaque())
    }

    deinit { unsafe tw_listener_free(listener) }

    private func track(_ s: UnsafeMutablePointer<wlr_surface>) {
        let e = unsafe SyncSurface(s)
        e.owner = self
        let ctx = unsafe Unmanaged.passUnretained(e).toOpaque()
        unsafe e.listeners.append(tw_listen(&s.pointee.events.commit, { ctx, _ in
            guard let ctx = unsafe ctx else { return }
            let e = unsafe Unmanaged<SyncSurface>.fromOpaque(ctx).takeUnretainedValue()
            unsafe e.owner?.committed(e.surface)
        }, unsafe ctx))
        unsafe e.listeners.append(tw_listen(&s.pointee.events.destroy, { ctx, _ in
            guard let ctx = unsafe ctx else { return }
            let e = unsafe Unmanaged<SyncSurface>.fromOpaque(ctx).takeUnretainedValue()
            unsafe e.owner?.surfaces.removeValue(forKey: UnsafeMutableRawPointer(e.surface))
        }, unsafe ctx))
        unsafe surfaces[UnsafeMutableRawPointer(s)] = e
    }

    /// wlroots 0.20 keeps the release point private; the protocol requires
    /// acquire and release together on a commit that attaches a buffer, so
    /// the acquire point stands for both here.
    private func committed(_ s: UnsafeMutablePointer<wlr_surface>) {
        guard unsafe s.pointee.current.committed & UInt32(WLR_SURFACE_STATE_BUFFER.rawValue) != 0,
              let buffer = unsafe s.pointee.current.buffer,
              let state = unsafe wlr_linux_drm_syncobj_v1_get_surface_state(s),
              unsafe state.pointee.acquire_timeline != nil else { return }
        // The compositor has no renderer (SurfaceRecord), so the buffer is the
        // surface's current one, held until the next commit replaces it.
        if unsafe wlr_linux_drm_syncobj_v1_state_signal_release_with_buffer(state, buffer) { releasesArmed += 1 }
    }

    /// A surface's acquire point, for the scene to wait on.
    static func acquire(_ s: UnsafeMutablePointer<wlr_surface>) -> (UnsafeMutablePointer<wlr_drm_syncobj_timeline>?, UInt64) {
        guard let state = unsafe wlr_linux_drm_syncobj_v1_get_surface_state(s) else { return (nil, 0) }
        return unsafe (state.pointee.acquire_timeline, state.pointee.acquire_point)
    }
}

// MARK: - Output management

/// wlr-output-management-v1, as the Displays pane (and `wlr-randr`) speak
/// it. Whole or not at all: the configuration is checked, every output's
/// new state test-committed, and only then committed. Privileged.
@safe // holds compositor-owned pointers only while its destroy listener keeps it registered, and frees its own listeners in deinit; pointer members stay unsafe-typed, so each dereference is marked `unsafe`
package final class OutputManagement {
    package let manager: UnsafeMutablePointer<wlr_output_manager_v1>
    private unowned let compositor: Compositor
    private var listeners: [UnsafeMutablePointer<tw_listener>?] = unsafe []
    package private(set) var applied = 0, tested = 0, refused = 0

    init?(compositor: Compositor) {
        guard let m = unsafe wlr_output_manager_v1_create(compositor.session.display) else { return nil }
        unsafe manager = unsafe m
        self.compositor = compositor
        let me = unsafe Unmanaged.passUnretained(self).toOpaque()
        unsafe listeners.append(tw_listen(&m.pointee.events.apply, { ctx, data in
            guard let ctx = unsafe ctx, let data = unsafe data else { return }
            unsafe Unmanaged<OutputManagement>.fromOpaque(ctx).takeUnretainedValue()
                .handle(data.assumingMemoryBound(to: wlr_output_configuration_v1.self), apply: true)
        }, unsafe me))
        unsafe listeners.append(tw_listen(&m.pointee.events.test, { ctx, data in
            guard let ctx = unsafe ctx, let data = unsafe data else { return }
            unsafe Unmanaged<OutputManagement>.fromOpaque(ctx).takeUnretainedValue()
                .handle(data.assumingMemoryBound(to: wlr_output_configuration_v1.self), apply: false)
        }, unsafe me))
        publish()
    }

    deinit { for unsafe l in unsafe listeners { unsafe tw_listener_free(l) } }

    /// Tell every client what is true now; position and scale are ours.
    package func publish() {
        guard let config = unsafe wlr_output_configuration_v1_create() else { return }
        for d in compositor.layout.displays {
            guard let o = unsafe compositor.session.output(named: d.name),
                  let head = unsafe wlr_output_configuration_head_v1_create(config, o) else { continue }
            unsafe head.pointee.state.x = d.x
            unsafe head.pointee.state.y = d.y
            unsafe head.pointee.state.scale = Float(d.scale)
        }
        unsafe wlr_output_manager_v1_set_configuration(manager, config)
    }

    private static func setting(_ h: UnsafeMutablePointer<wlr_output_configuration_head_v1>) -> DisplaySetting? {
        let st = unsafe h.pointee.state
        guard let o = unsafe st.output else { return nil }
        var w = unsafe st.custom_mode.width, ht = unsafe st.custom_mode.height, r = unsafe st.custom_mode.refresh
        if let m = unsafe st.mode { w = unsafe m.pointee.width; ht = unsafe m.pointee.height; r = unsafe m.pointee.refresh }
        if w == 0 || ht == 0 { w = unsafe o.pointee.width; ht = unsafe o.pointee.height }
        return unsafe DisplaySetting(name: String(cString: o.pointee.name), enabled: st.enabled, modeWidth: w, modeHeight: ht,
                              refreshMilliHz: r, x: st.x, y: st.y, scale: Double(st.scale))
    }

    private func handle(_ config: UnsafeMutablePointer<wlr_output_configuration_v1>, apply: Bool) {
        defer { unsafe wlr_output_configuration_v1_destroy(config) }
        func refuse(_ why: String) {
            refused += 1
            ServerLog.say("output configuration refused: \(why)")
            unsafe wlr_output_configuration_v1_send_failed(config)
        }
        var heads = unsafe [UnsafeMutablePointer<wlr_output_configuration_head_v1>?](repeating: nil, count: 32)
        let n = unsafe heads.withUnsafeMutableBufferPointer { unsafe tw_output_config_heads(config, $0.baseAddress, 32) }
        let asked = unsafe heads.prefix(min(n, 32)).compactMap { unsafe $0 }
        let settings = unsafe asked.compactMap(unsafe Self.setting)
        var problems = DisplaysConfig.problems(settings)
        for d in compositor.layout.displays where !settings.contains(where: { $0.name == d.name }) {
            problems.append("\(d.name) is not in the configuration (turning a display off is not supported yet)")
        }
        if !problems.isEmpty { return refuse(problems.joined(separator: "; ")) }
        for unsafe h in unsafe asked {
            guard let o = unsafe h.pointee.state.output else { continue }
            var os = unsafe wlr_output_state()
            unsafe wlr_output_state_init(&os)
            unsafe wlr_output_head_v1_state_apply(&h.pointee.state, &os)
            let ok = unsafe wlr_output_test_state(o, &os)
            unsafe wlr_output_state_finish(&os)
            if !ok { return refuse(unsafe "\(String(cString: o.pointee.name)) refused that mode or scale") }
        }
        guard apply else {
            tested += 1
            unsafe wlr_output_configuration_v1_send_succeeded(config)
            return
        }
        for unsafe h in unsafe asked {
            guard let o = unsafe h.pointee.state.output else { continue }
            var os = unsafe wlr_output_state()
            unsafe wlr_output_state_init(&os)
            unsafe wlr_output_head_v1_state_apply(&h.pointee.state, &os)
            let ok = unsafe wlr_output_commit_state(o, &os)
            unsafe wlr_output_state_finish(&os)
            if !ok { return refuse(unsafe "\(String(cString: o.pointee.name)) failed to commit after its test passed") }
        }
        // The main display stays the main one: the old order is kept.
        let boxes = compositor.layout.displays.compactMap { d in settings.first { $0.name == d.name }?.box }
        compositor.applyLayout(DisplayLayout(boxes))
        applied += 1
        unsafe wlr_output_configuration_v1_send_succeeded(config)
        publish()
    }
}

// MARK: - Text input and input method

@safe // holds compositor-owned pointers only while its destroy listener keeps it registered, and frees its own listeners in deinit; pointer members stay unsafe-typed, so each dereference is marked `unsafe`
final class TextInputEntry {
    let ti: UnsafeMutablePointer<wlr_text_input_v3>
    unowned let relay: TextInputRelay
    var listeners: [UnsafeMutablePointer<tw_listener>?] = unsafe []
    init(_ ti: UnsafeMutablePointer<wlr_text_input_v3>, relay: TextInputRelay) { unsafe self.ti = unsafe ti; self.relay = relay }
    deinit { for unsafe l in unsafe listeners { unsafe tw_listener_free(l) } }
    static func of(_ ctx: UnsafeMutableRawPointer) -> TextInputEntry { unsafe Unmanaged<TextInputEntry>.fromOpaque(ctx).takeUnretainedValue() }
}

/// text-input-v3 ↔ input-method-v2: without the relay there is no input
/// method on the desktop, and so no CJK. A text input is entered when its
/// surface gets the keyboard; the enabled one on the focused surface is
/// active, its state goes to the input method, and the method's commits
/// come back to it. Nothing here logs text: a commit can be a password.
/// (The method's keyboard grab and candidate popups are deferred: P2.7's
/// Done note.)
@safe // holds compositor-owned pointers only while its destroy listener keeps it registered, and frees its own listeners in deinit; pointer members stay unsafe-typed, so each dereference is marked `unsafe`
package final class TextInputRelay {
    private unowned let compositor: Compositor
    private let seat: UnsafeMutablePointer<wlr_seat>
    private var textInputs: [TextInputEntry] = []
    private var inputMethod: UnsafeMutablePointer<wlr_input_method_v2>?
    private var imListeners: [UnsafeMutablePointer<tw_listener>?] = unsafe []
    private var listeners: [UnsafeMutablePointer<tw_listener>?] = unsafe []
    private var active: UnsafeMutablePointer<wlr_text_input_v3>?
    package private(set) var enters = 0, enables = 0, activations = 0, commitsRelayed = 0

    init?(compositor: Compositor, seat: UnsafeMutablePointer<wlr_seat>) {
        let display = unsafe compositor.session.display
        guard let tim = unsafe wlr_text_input_manager_v3_create(display), let imm = unsafe wlr_input_method_manager_v2_create(display) else {
            return nil
        }
        self.compositor = compositor
        unsafe self.seat = unsafe seat
        let me = unsafe Unmanaged.passUnretained(self).toOpaque()
        unsafe listeners.append(tw_listen(&tim.pointee.events.new_text_input, { ctx, data in
            guard let ctx = unsafe ctx, let data = unsafe data else { return }
            unsafe Unmanaged<TextInputRelay>.fromOpaque(ctx).takeUnretainedValue()
                .newTextInput(data.assumingMemoryBound(to: wlr_text_input_v3.self))
        }, unsafe me))
        unsafe listeners.append(tw_listen(&imm.pointee.events.new_input_method, { ctx, data in
            guard let ctx = unsafe ctx, let data = unsafe data else { return }
            unsafe Unmanaged<TextInputRelay>.fromOpaque(ctx).takeUnretainedValue()
                .newInputMethod(data.assumingMemoryBound(to: wlr_input_method_v2.self))
        }, unsafe me))
        unsafe listeners.append(tw_listen(&seat.pointee.keyboard_state.events.focus_change, { ctx, data in
            guard let ctx = unsafe ctx, let data = unsafe data else { return }
            let e = unsafe data.assumingMemoryBound(to: wlr_seat_keyboard_focus_change_event.self)
            unsafe Unmanaged<TextInputRelay>.fromOpaque(ctx).takeUnretainedValue().focusChanged(to: e.pointee.new_surface)
        }, unsafe me))
    }

    deinit { for unsafe l in unsafe listeners + imListeners { unsafe tw_listener_free(l) } }

    private func client(_ s: UnsafeMutablePointer<wlr_surface>?) -> OpaquePointer? {
        guard let r = unsafe s?.pointee.resource else { return nil }
        return unsafe wl_resource_get_client(r)
    }

    private func newTextInput(_ ti: UnsafeMutablePointer<wlr_text_input_v3>) {
        let e = unsafe TextInputEntry(ti, relay: self)
        let ctx = unsafe Unmanaged.passUnretained(e).toOpaque()
        unsafe e.listeners.append(tw_listen(&ti.pointee.events.enable, { ctx, _ in
            guard let ctx = unsafe ctx else { return }
            let e = unsafe TextInputEntry.of(ctx); unsafe e.relay.enabled(e.ti)
        }, unsafe ctx))
        unsafe e.listeners.append(tw_listen(&ti.pointee.events.commit, { ctx, _ in
            guard let ctx = unsafe ctx else { return }
            let e = unsafe TextInputEntry.of(ctx); unsafe e.relay.committed(e.ti)
        }, unsafe ctx))
        unsafe e.listeners.append(tw_listen(&ti.pointee.events.disable, { ctx, _ in
            guard let ctx = unsafe ctx else { return }
            let e = unsafe TextInputEntry.of(ctx); if unsafe e.relay.active == e.ti { e.relay.deactivate() }
        }, unsafe ctx))
        unsafe e.listeners.append(tw_listen(&ti.pointee.events.destroy, { ctx, _ in
            guard let ctx = unsafe ctx else { return }
            let e = unsafe TextInputEntry.of(ctx)
            let r = e.relay
            if unsafe r.active == e.ti { r.deactivate() }
            r.textInputs.removeAll { $0 === e }
        }, unsafe ctx))
        textInputs.append(e)
        if let f = unsafe seat.pointee.keyboard_state.focused_surface, unsafe client(f) == wl_resource_get_client(ti.pointee.resource) {
            unsafe wlr_text_input_v3_send_enter(ti, f)
            enters += 1
        }
    }

    private func focusChanged(to surface: UnsafeMutablePointer<wlr_surface>?) {
        if unsafe active != nil { deactivate() }
        let c = unsafe client(surface)
        for e in textInputs {
            if unsafe e.ti.pointee.focused_surface != nil, unsafe e.ti.pointee.focused_surface != surface { unsafe wlr_text_input_v3_send_leave(e.ti) }
            if let surface = unsafe surface, let c = unsafe c, unsafe wl_resource_get_client(e.ti.pointee.resource) == c, unsafe e.ti.pointee.focused_surface != surface {
                unsafe wlr_text_input_v3_send_enter(e.ti, surface)
                enters += 1
            }
        }
    }

    private func sendState(_ ti: UnsafeMutablePointer<wlr_text_input_v3>) {
        guard let im = unsafe inputMethod else { return }
        let st = unsafe ti.pointee.current
        if unsafe ti.pointee.active_features & UInt32(WLR_TEXT_INPUT_V3_FEATURE_SURROUNDING_TEXT.rawValue) != 0 {
            unsafe wlr_input_method_v2_send_surrounding_text(im, st.surrounding.text ?? UnsafeMutablePointer(mutating: ""),
                                                      st.surrounding.cursor, st.surrounding.anchor)
        }
        unsafe wlr_input_method_v2_send_text_change_cause(im, st.text_change_cause)
        if unsafe ti.pointee.active_features & UInt32(WLR_TEXT_INPUT_V3_FEATURE_CONTENT_TYPE.rawValue) != 0 {
            unsafe wlr_input_method_v2_send_content_type(im, st.content_type.hint, st.content_type.purpose)
        }
        unsafe wlr_input_method_v2_send_done(im)
    }

    private func enabled(_ ti: UnsafeMutablePointer<wlr_text_input_v3>) {
        guard unsafe ti.pointee.focused_surface != nil else { return }
        unsafe active = unsafe ti
        enables += 1
        guard let im = unsafe inputMethod else { return }
        unsafe wlr_input_method_v2_send_activate(im)
        activations += 1
        unsafe sendState(ti)
    }

    private func committed(_ ti: UnsafeMutablePointer<wlr_text_input_v3>) {
        guard unsafe ti == active, unsafe ti.pointee.current_enabled else { return }
        unsafe sendState(ti)
    }

    private func deactivate() {
        unsafe active = nil
        guard let im = unsafe inputMethod else { return }
        unsafe wlr_input_method_v2_send_deactivate(im)
        unsafe wlr_input_method_v2_send_done(im)
    }

    private func newInputMethod(_ im: UnsafeMutablePointer<wlr_input_method_v2>) {
        guard unsafe inputMethod == nil else { unsafe wlr_input_method_v2_send_unavailable(im); return }
        unsafe inputMethod = unsafe im
        let me = unsafe Unmanaged.passUnretained(self).toOpaque()
        unsafe imListeners.append(tw_listen(&im.pointee.events.commit, { ctx, _ in
            guard let ctx = unsafe ctx else { return }
            unsafe Unmanaged<TextInputRelay>.fromOpaque(ctx).takeUnretainedValue().methodCommitted()
        }, unsafe me))
        unsafe imListeners.append(tw_listen(&im.pointee.events.destroy, { ctx, _ in
            guard let ctx = unsafe ctx else { return }
            let r = unsafe Unmanaged<TextInputRelay>.fromOpaque(ctx).takeUnretainedValue()
            for unsafe l in unsafe r.imListeners { unsafe tw_listener_free(l) }
            unsafe r.imListeners = unsafe []
            unsafe r.inputMethod = nil
            if let ti = unsafe r.active { unsafe wlr_text_input_v3_send_preedit_string(ti, nil, 0, 0); unsafe wlr_text_input_v3_send_done(ti) }
        }, unsafe me))
        if let ti = unsafe active { unsafe wlr_input_method_v2_send_activate(im); activations += 1; unsafe sendState(ti) }
    }

    private func methodCommitted() {
        guard let im = unsafe inputMethod, let ti = unsafe active else { return }
        let st = unsafe im.pointee.current
        unsafe wlr_text_input_v3_send_preedit_string(ti, st.preedit.text, st.preedit.cursor_begin, st.preedit.cursor_end)
        if let text = unsafe st.commit_text { unsafe wlr_text_input_v3_send_commit_string(ti, text) }
        if unsafe st.delete.before_length > 0 || st.delete.after_length > 0 {
            unsafe wlr_text_input_v3_send_delete_surrounding_text(ti, st.delete.before_length, st.delete.after_length)
        }
        unsafe wlr_text_input_v3_send_done(ti)
        commitsRelayed += 1
    }
}

// MARK: - Idle

@safe // holds compositor-owned pointers only while its destroy listener keeps it registered, and frees its own listeners in deinit; pointer members stay unsafe-typed, so each dereference is marked `unsafe`
final class InhibitorEntry {
    let surface: UnsafeMutablePointer<wlr_surface>
    var listener: UnsafeMutablePointer<tw_listener>?
    weak var owner: Idle?
    init(_ s: UnsafeMutablePointer<wlr_surface>) { unsafe surface = unsafe s }
    deinit { unsafe tw_listener_free(listener) }
}

/// ext-idle-notify-v1 and idle-inhibit-v1: one idea of "idle" on the
/// desktop. Every input is activity; while a visible surface holds an
/// inhibitor (a video, a presentation), nobody is told the session is idle.
/// Sleeping the displays is deferred (no Energy Saver preferences yet).
@safe // holds compositor-owned pointers only while its destroy listener keeps it registered, and frees its own listeners in deinit; pointer members stay unsafe-typed, so each dereference is marked `unsafe`
package final class Idle {
    private unowned let compositor: Compositor
    private let notifier: UnsafeMutablePointer<wlr_idle_notifier_v1>?
    private var inhibitors: [InhibitorEntry] = []
    private var listener: UnsafeMutablePointer<tw_listener>?
    package private(set) var inhibited = false
    /// The pointer rests in a hot corner set to "never": idle is held back as for an inhibitor (HotCorners.swift).
    package var heldByCorner = false { didSet { if heldByCorner != oldValue { refresh() } } }
    package var inhibitorCount: Int { inhibitors.count }

    init(compositor: Compositor) {
        self.compositor = compositor
        let display = unsafe compositor.session.display
        unsafe notifier = unsafe wlr_idle_notifier_v1_create(display)
        guard let im = unsafe wlr_idle_inhibit_v1_create(display) else { return }
        unsafe listener = unsafe tw_listen(&im.pointee.events.new_inhibitor, { ctx, data in
            guard let ctx = unsafe ctx, let data = unsafe data else { return }
            unsafe Unmanaged<Idle>.fromOpaque(ctx).takeUnretainedValue()
                .newInhibitor(data.assumingMemoryBound(to: wlr_idle_inhibitor_v1.self))
        }, unsafe Unmanaged.passUnretained(self).toOpaque())
    }

    deinit { unsafe tw_listener_free(listener) }

    private func newInhibitor(_ i: UnsafeMutablePointer<wlr_idle_inhibitor_v1>) {
        guard let s = unsafe i.pointee.surface else { return }
        let e = unsafe InhibitorEntry(s)
        e.owner = self
        unsafe e.listener = unsafe tw_listen(&i.pointee.events.destroy, { ctx, _ in
            guard let ctx = unsafe ctx else { return }
            let e = unsafe Unmanaged<InhibitorEntry>.fromOpaque(ctx).takeUnretainedValue()
            e.owner?.inhibitors.removeAll { $0 === e }
            e.owner?.refresh()
        }, unsafe Unmanaged.passUnretained(e).toOpaque())
        inhibitors.append(e)
        refresh()
    }

    /// A key, a motion, a button.
    func activity(seat: UnsafeMutablePointer<wlr_seat>) {
        if let n = unsafe notifier { unsafe wlr_idle_notifier_v1_notify_activity(n, seat) }
    }

    /// An inhibitor counts while its surface can be seen.
    package func refresh() {
        let now = heldByCorner || inhibitors.contains { e in
            let root = unsafe wlr_surface_get_root_surface(e.surface)
            return compositor.toplevels.contains { unsafe $0.mapped && !$0.concealed && $0.surface == root }
                || compositor.layers.contains { unsafe $0.mapped && $0.surface == root }
        }
        guard now != inhibited else { return }
        inhibited = now
        if let n = unsafe notifier { unsafe wlr_idle_notifier_v1_set_inhibited(n, now) }
    }
}

// MARK: - Foreign toplevel lists

/// The shell's view of every window through the standard lists:
/// wlr-foreign-toplevel-management (what taskbars and the Dock of other
/// desktops read, and act on) and ext-foreign-toplevel-list (read-only).
/// Both privileged: an ordinary app may not list other apps' windows.
@safe // holds compositor-owned pointers only while its destroy listener keeps it registered, and frees its own listeners in deinit; pointer members stay unsafe-typed, so each dereference is marked `unsafe`
package final class ForeignToplevels {
    package let wlrManager: UnsafeMutablePointer<wlr_foreign_toplevel_manager_v1>?
    package let extList: UnsafeMutablePointer<wlr_ext_foreign_toplevel_list_v1>?

    init(display: OpaquePointer) {
        unsafe wlrManager = unsafe wlr_foreign_toplevel_manager_v1_create(display)
        unsafe extList = unsafe wlr_ext_foreign_toplevel_list_v1_create(display, 1)
    }
}

@safe // holds compositor-owned pointers only while its destroy listener keeps it registered, and frees its own listeners in deinit; pointer members stay unsafe-typed, so each dereference is marked `unsafe`
final class ForeignHandle {
    var wlr: UnsafeMutablePointer<wlr_foreign_toplevel_handle_v1>?
    var ext: UnsafeMutablePointer<wlr_ext_foreign_toplevel_handle_v1>?
    var listeners: [UnsafeMutablePointer<tw_listener>?] = unsafe []
    weak var toplevel: Toplevel?
    var title = "", appID = ""
    deinit {
        for unsafe l in unsafe listeners { unsafe tw_listener_free(l) }
        if let wlr = unsafe wlr { unsafe wlr_foreign_toplevel_handle_v1_destroy(wlr) }
        if let ext = unsafe ext { unsafe wlr_ext_foreign_toplevel_handle_v1_destroy(ext) }
    }
}

extension Compositor {
    /// A mapped window joins the lists; its handle follows its state.
    func publishForeign(_ t: Toplevel) {
        guard let f = foreign, t.foreignHandle == nil else { return }
        let h = ForeignHandle()
        h.toplevel = t
        t.foreignHandle = h
        if let m = unsafe f.wlrManager, let w = unsafe wlr_foreign_toplevel_handle_v1_create(m) {
            unsafe h.wlr = unsafe w
            let ctx = unsafe Unmanaged.passUnretained(h).toOpaque()
            unsafe h.listeners.append(tw_listen(&w.pointee.events.request_activate, { ctx, _ in
                guard let ctx = unsafe ctx, let t = unsafe Unmanaged<ForeignHandle>.fromOpaque(ctx).takeUnretainedValue().toplevel else { return }
                t.compositorRef?.activate(window: t)
            }, unsafe ctx))
            unsafe h.listeners.append(tw_listen(&w.pointee.events.request_close, { ctx, _ in
                guard let ctx = unsafe ctx, let t = unsafe Unmanaged<ForeignHandle>.fromOpaque(ctx).takeUnretainedValue().toplevel else { return }
                t.sendClose()
            }, unsafe ctx))
            unsafe h.listeners.append(tw_listen(&w.pointee.events.request_minimize, { ctx, data in
                guard let ctx = unsafe ctx, let data = unsafe data, let t = unsafe Unmanaged<ForeignHandle>.fromOpaque(ctx).takeUnretainedValue().toplevel else { return }
                unsafe t.compositorRef?.setMinimized(t, data.assumingMemoryBound(to: wlr_foreign_toplevel_handle_v1_minimized_event.self).pointee.minimized)
            }, unsafe ctx))
            // The Dock names the rectangle of this window's tile: where its
            // minimise and restore effects go.
            unsafe h.listeners.append(tw_listen(&w.pointee.events.set_rectangle, { ctx, data in
                guard let ctx = unsafe ctx, let data = unsafe data, let t = unsafe Unmanaged<ForeignHandle>.fromOpaque(ctx).takeUnretainedValue().toplevel else { return }
                let e = unsafe data.assumingMemoryBound(to: wlr_foreign_toplevel_handle_v1_set_rectangle_event.self).pointee
                unsafe t.compositorRef?.setMinimiseTarget(t, surface: e.surface, x: e.x, y: e.y, width: e.width, height: e.height)
            }, unsafe ctx))
            unsafe h.listeners.append(tw_listen(&w.pointee.events.request_maximize, { ctx, data in
                guard let ctx = unsafe ctx, let data = unsafe data, let t = unsafe Unmanaged<ForeignHandle>.fromOpaque(ctx).takeUnretainedValue().toplevel else { return }
                unsafe t.compositorRef?.setMaximized(t, data.assumingMemoryBound(to: wlr_foreign_toplevel_handle_v1_maximized_event.self).pointee.maximized)
            }, unsafe ctx))
        }
        updateForeign(t)
    }

    func updateForeign(_ t: Toplevel) {
        guard let h = t.foreignHandle else { return }
        let title = t.title ?? "", app = t.appID ?? ""
        if let w = unsafe h.wlr {
            if title != h.title { unsafe wlr_foreign_toplevel_handle_v1_set_title(w, title) }
            if app != h.appID { unsafe wlr_foreign_toplevel_handle_v1_set_app_id(w, app) }
            unsafe wlr_foreign_toplevel_handle_v1_set_activated(w, seat?.focused === t)
            unsafe wlr_foreign_toplevel_handle_v1_set_minimized(w, t.minimized)
            unsafe wlr_foreign_toplevel_handle_v1_set_maximized(w, t.maximized)
            unsafe wlr_foreign_toplevel_handle_v1_set_fullscreen(w, t.fullscreen)
        }
        if unsafe h.ext == nil, let list = unsafe foreign?.extList {
            var st = unsafe wlr_ext_foreign_toplevel_handle_v1_state()
            unsafe h.ext = unsafe title.withCString { tp in unsafe app.withCString { ap in
                unsafe st.title = unsafe tp; unsafe st.app_id = unsafe ap
                return unsafe wlr_ext_foreign_toplevel_handle_v1_create(list, &st)
            } }
        } else if let e = unsafe h.ext, title != h.title || app != h.appID {
            var st = unsafe wlr_ext_foreign_toplevel_handle_v1_state()
            unsafe title.withCString { tp in unsafe app.withCString { ap in
                unsafe st.title = unsafe tp; unsafe st.app_id = unsafe ap
                unsafe wlr_ext_foreign_toplevel_handle_v1_update_state(e, &st)
            } }
        }
        h.title = title; h.appID = app
    }

    func withdrawForeign(_ t: Toplevel) {
        t.foreignHandle = nil
    }
}
