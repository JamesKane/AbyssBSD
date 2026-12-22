// SPDX-License-Identifier: BSD-2-Clause
//
// The seat: pointer, keyboard and touch, focus, and the pointer's picture
// (PHASE2 P2.6). From ADE (e329b0c2^/381a0bc4, undertow Seat.swift),
// relicensed BSD-2-Clause by the owner, without islands, shoals, agents,
// Ebb, the keybind table file or the rc.conf keymap translation.
//
// The pointer's position is ours (layout points); hit-testing walks popups,
// then windows front to back, each window's frame before the window under
// it. A press on a server-drawn frame is answered here and forwarded to
// nobody: no client owns those pixels. Jaguar's rules: focus follows click,
// a click raises the one window clicked, the traffic lights act on release
// inside the light that was pressed, and hovering any light shows all three
// lights' symbols.

@_spi(Otorongo) import CoreGraphics
import CWlroots
import CXkb
import Foundation

#if canImport(Glibc)
import Glibc
@_spi(Otorongo) import Appearance
#endif

@safe // holds compositor-owned pointers only while its destroy listener keeps it registered, and frees its own listeners in deinit; pointer members stay unsafe-typed, so each dereference is marked `unsafe`
package final class Seat {
    package let seat: UnsafeMutablePointer<wlr_seat>
    private unowned let compositor: Compositor
    private var listeners: [UnsafeMutablePointer<tw_listener>?] = unsafe []
    /// Listeners that belong to one input device: freed when it goes, or
    /// wlroots asserts on a destroy signal still listened to (ADE §2.41).
    private var deviceListeners: [UnsafeMutableRawPointer: [UnsafeMutablePointer<tw_listener>?]] = unsafe [:]
    private var capabilities: UInt32 = 0
    private let keyboardDefaults: UserDefaults?

    // MARK: Hooks the shell answers (Phase 4); nil: the WindowServer's own

    /// ⌥⌘-Esc: Force Quit, sent to the shell with the frontmost app's client.
    package var onForceQuit: ((OpaquePointer?) -> Void)?
    /// ⌘-Tab (forward) and ⌘-⇧-Tab: the application switcher. Nil cycles
    /// applications here.
    /// True when somebody else draws the switcher, and is to hear how the
    /// switching ends.
    package var onApplicationSwitch: ((Bool) -> Bool)?
    package var onSwitchEnded: ((_ cancelled: Bool) -> Void)?
    /// A ⌘ key with no window and no menu to have it: true when taken.
    package var onWindowlessKey: ((_ keysym: UInt32, _ modifiers: UInt32) -> Bool)?
    /// A shell is switching applications: until ⌘ is let go.
    private var isSwitching = false

    private func endSwitching(cancelled: Bool) {
        guard isSwitching else { return }
        isSwitching = false
        onSwitchEnded?(cancelled)
    }

    // MARK: State

    /// The pointer, in layout points.
    package private(set) var cursorX = 0.0, cursorY = 0.0
    /// The window with keyboard focus: the active window.
    package private(set) weak var focused: Toplevel?

    package enum CursorImage: Equatable {
        case shape(PointerArt.Shape)
        /// A surface the client with the pointer gave.
        case client
        case hidden
    }
    package private(set) var cursorImage: CursorImage = .shape(.default)
    package private(set) var cursorSurface: UnsafeMutablePointer<wlr_surface>?
    private var cursorHotX: Int32 = 0, cursorHotY: Int32 = 0
    private var cursorSurfaceListeners: [UnsafeMutablePointer<tw_listener>?] = unsafe []
    private var cursorNode: StageNode?
    private var dragIconNode: StageNode?
    private var dragIconListener: UnsafeMutablePointer<tw_listener>?

    /// The surface a button went down on, its client, and where its origin
    /// was: whose the pointer is while any button stays down.
    private var held: (client: OpaquePointer, surface: UnsafeMutablePointer<wlr_surface>, x: Double, y: Double)?
    /// The lights being pressed: acted on at release, inside the same light.
    private var pressedLight: (window: Toplevel, button: FrameArt.Button)?
    /// The window whose lights the pointer is over.
    private weak var hoveredFrame: Toplevel?
    /// Keys whose press the WindowServer took: their release is too.
    private var consumedKeys: Set<UInt32> = []
    /// Where each touch point's surface sits, so motion is in its coordinates.
    private var touchOrigins: [Int32: (x: Double, y: Double)] = [:]

    private var standInPointers: [UnsafeMutablePointer<wlr_pointer>] = unsafe []
    private var standInKeyboards: [UnsafeMutablePointer<wlr_keyboard>] = unsafe []

    // Witnesses.
    package private(set) var selectionsAccepted = 0
    package private(set) var primarySelectionsAccepted = 0
    package private(set) var dragsStarted = 0
    package private(set) var frameClicks = 0
    package private(set) var keybindsFired = 0
    package private(set) var cursorRequests = 0, cursorRefused = 0

    package init(compositor: Compositor, keyboardDefaults: UserDefaults? = nil) throws(CompositorError) {
        self.compositor = compositor
        self.keyboardDefaults = keyboardDefaults
        let m = compositor.layout.main ?? DisplayBox(name: "", x: 0, y: 0, width: 2, height: 2)
        cursorX = Double(m.x) + Double(m.width) / 2
        cursorY = Double(m.y) + Double(m.height) / 2
        let display = unsafe compositor.session.display
        guard let s = unsafe wlr_seat_create(display, "seat0") else { throw .noGlobal("wl_seat") }
        unsafe seat = unsafe s
        compositor.seat = self
        // A Jaguar machine always has a keyboard and a mouse: offer both from
        // the start, so every client binds wl_pointer and wl_keyboard as it
        // connects. Were the capabilities offered only when a device first
        // appears, the first keys of a keyboard plugged in later (a virtual
        // one, a USB one) would reach a client that has not yet asked for its
        // wl_keyboard, and be lost (PHASE3 P3.9: the jail's sample tests).
        addCapability(UInt32(WL_SEAT_CAPABILITY_POINTER.rawValue) | UInt32(WL_SEAT_CAPABILITY_KEYBOARD.rawValue))

        let me = unsafe Unmanaged.passUnretained(self).toOpaque()
        unsafe listeners.append(tw_listen(&compositor.session.backend.pointee.events.new_input, { ctx, data in
            guard let ctx = unsafe ctx, let data = unsafe data else { return }
            unsafe Unmanaged<Seat>.fromOpaque(ctx).takeUnretainedValue().attach(device: data.assumingMemoryBound(to: wlr_input_device.self))
        }, unsafe me))
        for unsafe d in unsafe compositor.session.takeStartupInputs() { unsafe attach(device: d) }

        // Virtual devices: how a test harness or an on-screen keyboard drives
        // the seat as a person would.
        guard let vp = unsafe wlr_virtual_pointer_manager_v1_create(display) else { throw .noGlobal("zwlr_virtual_pointer_manager_v1") }
        unsafe listeners.append(tw_listen(&vp.pointee.events.new_virtual_pointer, { ctx, data in
            guard let ctx = unsafe ctx, let data = unsafe data else { return }
            let ev = unsafe data.assumingMemoryBound(to: wlr_virtual_pointer_v1_new_pointer_event.self)
            guard let p = unsafe ev.pointee.new_pointer else { return }
            unsafe Unmanaged<Seat>.fromOpaque(ctx).takeUnretainedValue().attach(pointer: &p.pointee.pointer)
        }, unsafe me))
        guard let vk = unsafe wlr_virtual_keyboard_manager_v1_create(display) else { throw .noGlobal("zwp_virtual_keyboard_manager_v1") }
        unsafe listeners.append(tw_listen(&vk.pointee.events.new_virtual_keyboard, { ctx, data in
            guard let ctx = unsafe ctx, let data = unsafe data else { return }
            let k = unsafe data.assumingMemoryBound(to: wlr_virtual_keyboard_v1.self)
            unsafe Unmanaged<Seat>.fromOpaque(ctx).takeUnretainedValue().attach(keyboard: &k.pointee.keyboard)
        }, unsafe me))

        // The clipboard and the primary selection: wlroots checks the serial;
        // the compositor has to accept, or every copy goes nowhere.
        unsafe listeners.append(tw_listen(&s.pointee.events.request_set_selection, { ctx, data in
            guard let ctx = unsafe ctx, let data = unsafe data else { return }
            let seat = unsafe Unmanaged<Seat>.fromOpaque(ctx).takeUnretainedValue()
            let ev = unsafe data.assumingMemoryBound(to: wlr_seat_request_set_selection_event.self)
            unsafe wlr_seat_set_selection(seat.seat, ev.pointee.source, ev.pointee.serial)
            seat.selectionsAccepted += 1
        }, unsafe me))
        unsafe listeners.append(tw_listen(&s.pointee.events.request_set_primary_selection, { ctx, data in
            guard let ctx = unsafe ctx, let data = unsafe data else { return }
            let seat = unsafe Unmanaged<Seat>.fromOpaque(ctx).takeUnretainedValue()
            let ev = unsafe data.assumingMemoryBound(to: wlr_seat_request_set_primary_selection_event.self)
            unsafe wlr_seat_set_primary_selection(seat.seat, ev.pointee.source, ev.pointee.serial)
            seat.primarySelectionsAccepted += 1
        }, unsafe me))
        // Drag and drop: only from a press the client really received.
        unsafe listeners.append(tw_listen(&s.pointee.events.request_start_drag, { ctx, data in
            guard let ctx = unsafe ctx, let data = unsafe data else { return }
            let seat = unsafe Unmanaged<Seat>.fromOpaque(ctx).takeUnretainedValue()
            let ev = unsafe data.assumingMemoryBound(to: wlr_seat_request_start_drag_event.self)
            guard let drag = unsafe ev.pointee.drag else { return }
            if unsafe wlr_seat_validate_pointer_grab_serial(seat.seat, ev.pointee.origin, ev.pointee.serial) {
                unsafe wlr_seat_start_pointer_drag(seat.seat, drag, ev.pointee.serial)
            } else if let src = unsafe drag.pointee.source {
                unsafe wlr_data_source_destroy(src)
            }
        }, unsafe me))
        unsafe listeners.append(tw_listen(&s.pointee.events.start_drag, { ctx, data in
            guard let ctx = unsafe ctx, let data = unsafe data else { return }
            let seat = unsafe Unmanaged<Seat>.fromOpaque(ctx).takeUnretainedValue()
            seat.dragsStarted += 1
            unsafe seat.startDragIcon(data.assumingMemoryBound(to: wlr_drag.self).pointee.icon)
        }, unsafe me))
        // The pointer's picture: a client may set it only while it has the
        // pointer, or a window behind could change the cursor over another.
        unsafe listeners.append(tw_listen(&s.pointee.events.request_set_cursor, { ctx, data in
            guard let ctx = unsafe ctx, let data = unsafe data else { return }
            let seat = unsafe Unmanaged<Seat>.fromOpaque(ctx).takeUnretainedValue()
            let ev = unsafe data.assumingMemoryBound(to: wlr_seat_pointer_request_set_cursor_event.self)
            guard unsafe ev.pointee.seat_client == seat.seat.pointee.pointer_state.focused_client else {
                seat.cursorRefused += 1
                return
            }
            seat.cursorRequests += 1
            if let surface = unsafe ev.pointee.surface {
                unsafe seat.setCursor(surface: surface, hotX: ev.pointee.hotspot_x, hotY: ev.pointee.hotspot_y)
            } else {
                seat.setCursor(.hidden)
            }
        }, unsafe me))
        if let shapes = unsafe wlr_cursor_shape_manager_v1_create(display, 1) {
            unsafe listeners.append(tw_listen(&shapes.pointee.events.request_set_shape, { ctx, data in
                guard let ctx = unsafe ctx, let data = unsafe data else { return }
                let seat = unsafe Unmanaged<Seat>.fromOpaque(ctx).takeUnretainedValue()
                let ev = unsafe data.assumingMemoryBound(to: wlr_cursor_shape_manager_v1_request_set_shape_event.self)
                guard unsafe ev.pointee.device_type == WLR_CURSOR_SHAPE_MANAGER_V1_DEVICE_TYPE_POINTER,
                      unsafe ev.pointee.seat_client == seat.seat.pointee.pointer_state.focused_client,
                      let name = unsafe wlr_cursor_shape_v1_name(ev.pointee.shape) else {
                    seat.cursorRefused += 1
                    return
                }
                seat.cursorRequests += 1
                // A shape the theme doesn't draw shows the arrow.
                unsafe seat.setCursor(.shape(PointerArt.Shape(rawValue: String(cString: name)) ?? .default))
            }, unsafe me))
        }
        unsafe listeners.append(tw_listen(&s.pointee.pointer_state.events.focus_change, { ctx, data in
            guard let ctx = unsafe ctx, let data = unsafe data else { return }
            let seat = unsafe Unmanaged<Seat>.fromOpaque(ctx).takeUnretainedValue()
            let ev = unsafe data.assumingMemoryBound(to: wlr_seat_pointer_focus_change_event.self)
            if unsafe ev.pointee.old_surface != ev.pointee.new_surface { seat.setCursor(.shape(.default)) }
        }, unsafe me))
        updateCursorNode()
    }

    deinit {
        for unsafe l in unsafe listeners { unsafe tw_listener_free(l) }
        for unsafe l in unsafe cursorSurfaceListeners { unsafe tw_listener_free(l) }
        unsafe tw_listener_free(dragIconListener)
        for unsafe group in unsafe deviceListeners.values { for unsafe l in unsafe group { unsafe tw_listener_free(l) } }
        unsafe deviceListeners = unsafe [:]
        for unsafe p in unsafe standInPointers { unsafe tw_stand_in_pointer_destroy(p) }
        for unsafe k in unsafe standInKeyboards { unsafe tw_stand_in_keyboard_destroy(k) }
    }

    private static func ms() -> UInt32 { UInt32(truncatingIfNeeded: Mono.now() / 1_000_000) }

    // MARK: - Devices

    private func forget(device: UnsafeMutableRawPointer) {
        guard let group = unsafe deviceListeners.removeValue(forKey: device) else { return }
        for unsafe l in unsafe group { unsafe tw_listener_free(l) }
    }

    private func attach(device: UnsafeMutablePointer<wlr_input_device>) {
        switch unsafe device.pointee.type {
        case WLR_INPUT_DEVICE_POINTER:
            if let p = unsafe wlr_pointer_from_input_device(device) { unsafe attach(pointer: p) }
        case WLR_INPUT_DEVICE_KEYBOARD:
            if let k = unsafe wlr_keyboard_from_input_device(device) {
                // Before attaching: setting the seat's keyboard is what sends
                // clients the keymap.
                unsafe giveKeymap(to: k)
                unsafe attach(keyboard: k)
                // A keyboard the backend announces has no key down: after a
                // VT switch libinput announces them all again.
                clearModifiersSeenByClients()
            }
        case WLR_INPUT_DEVICE_TOUCH:
            if let t = unsafe wlr_touch_from_input_device(device) { unsafe attach(touch: t) }
        default:
            break
        }
    }

    private func attach(pointer: UnsafeMutablePointer<wlr_pointer>) {
        let me = unsafe Unmanaged.passUnretained(self).toOpaque()
        var group: [UnsafeMutablePointer<tw_listener>?] = unsafe []
        unsafe group.append(tw_listen(&pointer.pointee.events.motion_absolute, { ctx, data in
            guard let ctx = unsafe ctx, let data = unsafe data else { return }
            let s = unsafe Unmanaged<Seat>.fromOpaque(ctx).takeUnretainedValue()
            let e = unsafe data.assumingMemoryBound(to: wlr_pointer_motion_absolute_event.self)
            // Absolute devices span the whole layout, 0…1.
            let b = s.compositor.layout.bounds
            unsafe s.moveCursor(to: Double(b.x) + e.pointee.x * Double(b.width), Double(b.y) + e.pointee.y * Double(b.height),
                         timeMsec: e.pointee.time_msec)
        }, unsafe me))
        unsafe group.append(tw_listen(&pointer.pointee.events.motion, { ctx, data in
            guard let ctx = unsafe ctx, let data = unsafe data else { return }
            let s = unsafe Unmanaged<Seat>.fromOpaque(ctx).takeUnretainedValue()
            let e = unsafe data.assumingMemoryBound(to: wlr_pointer_motion_event.self)
            unsafe s.relativeMotion(e)
        }, unsafe me))
        unsafe group.append(tw_listen(&pointer.pointee.events.button, { ctx, data in
            guard let ctx = unsafe ctx, let data = unsafe data else { return }
            let s = unsafe Unmanaged<Seat>.fromOpaque(ctx).takeUnretainedValue()
            let e = unsafe data.assumingMemoryBound(to: wlr_pointer_button_event.self)
            unsafe s.button(e.pointee.button, state: e.pointee.state, timeMsec: e.pointee.time_msec)
        }, unsafe me))
        unsafe group.append(tw_listen(&pointer.pointee.events.axis, { ctx, data in
            guard let ctx = unsafe ctx, let data = unsafe data else { return }
            let s = unsafe Unmanaged<Seat>.fromOpaque(ctx).takeUnretainedValue()
            let e = unsafe data.assumingMemoryBound(to: wlr_pointer_axis_event.self)
            unsafe wlr_seat_pointer_notify_axis(s.seat, e.pointee.time_msec, e.pointee.orientation, e.pointee.delta,
                                         e.pointee.delta_discrete, e.pointee.source, e.pointee.relative_direction)
        }, unsafe me))
        unsafe group.append(tw_listen(&pointer.pointee.events.frame, { ctx, _ in
            guard let ctx = unsafe ctx else { return }
            unsafe wlr_seat_pointer_notify_frame(Unmanaged<Seat>.fromOpaque(ctx).takeUnretainedValue().seat)
        }, unsafe me))
        unsafe group.append(tw_listen(&pointer.pointee.base.events.destroy, { ctx, data in
            guard let ctx = unsafe ctx, let data = unsafe data else { return }
            guard let p = unsafe wlr_pointer_from_input_device(data.assumingMemoryBound(to: wlr_input_device.self)) else { return }
            unsafe Unmanaged<Seat>.fromOpaque(ctx).takeUnretainedValue().forget(device: UnsafeMutableRawPointer(p))
        }, unsafe me))
        unsafe deviceListeners[UnsafeMutableRawPointer(pointer)] = unsafe group
        addCapability(UInt32(WL_SEAT_CAPABILITY_POINTER.rawValue))
    }

    private func attach(keyboard: UnsafeMutablePointer<wlr_keyboard>) {
        let me = unsafe Unmanaged.passUnretained(self).toOpaque()
        var group: [UnsafeMutablePointer<tw_listener>?] = unsafe []
        unsafe group.append(tw_listen(&keyboard.pointee.events.key, { ctx, data in
            guard let ctx = unsafe ctx, let data = unsafe data else { return }
            let s = unsafe Unmanaged<Seat>.fromOpaque(ctx).takeUnretainedValue()
            let e = unsafe data.assumingMemoryBound(to: wlr_keyboard_key_event.self)
            s.compositor.stage.noteInput(at: Mono.now())
            if unsafe e.pointee.state == WL_KEYBOARD_KEY_STATE_PRESSED { s.unansweredInputAt = Mono.now() }
            unsafe s.compositor.idle?.activity(seat: s.seat)
            // The WindowServer hears it first: after this line the focused
            // client has it and the WindowServer never sees it again.
            if let kbd = unsafe wlr_seat_get_keyboard(s.seat), unsafe s.intercept(e, keyboard: kbd) { return }
            unsafe wlr_seat_keyboard_notify_key(s.seat, e.pointee.time_msec, e.pointee.keycode, UInt32(e.pointee.state.rawValue))
        }, unsafe me))
        unsafe group.append(tw_listen(&keyboard.pointee.events.modifiers, { ctx, data in
            guard let ctx = unsafe ctx, let data = unsafe data else { return }
            let s = unsafe Unmanaged<Seat>.fromOpaque(ctx).takeUnretainedValue()
            let kbd = unsafe data.assumingMemoryBound(to: wlr_keyboard.self)
            if unsafe wlr_keyboard_get_modifiers(kbd) & Seat.modLogo == 0 { s.endSwitching(cancelled: false) }
            unsafe wlr_seat_keyboard_notify_modifiers(s.seat, &kbd.pointee.modifiers)
        }, unsafe me))
        unsafe group.append(tw_listen(&keyboard.pointee.base.events.destroy, { ctx, data in
            guard let ctx = unsafe ctx, let data = unsafe data else { return }
            guard let k = unsafe wlr_keyboard_from_input_device(data.assumingMemoryBound(to: wlr_input_device.self)) else { return }
            unsafe Unmanaged<Seat>.fromOpaque(ctx).takeUnretainedValue().forget(device: UnsafeMutableRawPointer(k))
        }, unsafe me))
        unsafe deviceListeners[UnsafeMutableRawPointer(keyboard)] = unsafe group
        unsafe wlr_seat_set_keyboard(seat, keyboard)
        addCapability(UInt32(WL_SEAT_CAPABILITY_KEYBOARD.rawValue))
        // Whoever was to have the keys before any keyboard existed is told
        // now (ADE P9.2): a layer surface with an open menu, else the window.
        if let l = keyboardLayer { unsafe enterKeyboardPastGrabs(l.surface) } else if let t = focused { unsafe enterKeyboard(t.surface) }
    }

    private func attach(touch: UnsafeMutablePointer<wlr_touch>) {
        let me = unsafe Unmanaged.passUnretained(self).toOpaque()
        var group: [UnsafeMutablePointer<tw_listener>?] = unsafe []
        unsafe group.append(tw_listen(&touch.pointee.events.down, { ctx, data in
            guard let ctx = unsafe ctx, let data = unsafe data else { return }
            let s = unsafe Unmanaged<Seat>.fromOpaque(ctx).takeUnretainedValue()
            let e = unsafe data.assumingMemoryBound(to: wlr_touch_down_event.self)
            let (x, y) = unsafe s.layoutPoint(e.pointee.x, e.pointee.y)
            guard case .surface(let surface, let sx, let sy, let owner)? = s.target(at: x, y) else { return }
            if case .window(let t) = owner { s.focus(t) }
            unsafe s.touchOrigins[e.pointee.touch_id] = (x - sx, y - sy)
            _ = unsafe wlr_seat_touch_notify_down(s.seat, surface, e.pointee.time_msec, e.pointee.touch_id, sx, sy)
        }, unsafe me))
        unsafe group.append(tw_listen(&touch.pointee.events.motion, { ctx, data in
            guard let ctx = unsafe ctx, let data = unsafe data else { return }
            let s = unsafe Unmanaged<Seat>.fromOpaque(ctx).takeUnretainedValue()
            let e = unsafe data.assumingMemoryBound(to: wlr_touch_motion_event.self)
            guard let o = unsafe s.touchOrigins[e.pointee.touch_id] else { return }
            let (x, y) = unsafe s.layoutPoint(e.pointee.x, e.pointee.y)
            unsafe wlr_seat_touch_notify_motion(s.seat, e.pointee.time_msec, e.pointee.touch_id, x - o.x, y - o.y)
        }, unsafe me))
        unsafe group.append(tw_listen(&touch.pointee.events.up, { ctx, data in
            guard let ctx = unsafe ctx, let data = unsafe data else { return }
            let s = unsafe Unmanaged<Seat>.fromOpaque(ctx).takeUnretainedValue()
            let e = unsafe data.assumingMemoryBound(to: wlr_touch_up_event.self)
            guard unsafe s.touchOrigins.removeValue(forKey: e.pointee.touch_id) != nil else { return }
            _ = unsafe wlr_seat_touch_notify_up(s.seat, e.pointee.time_msec, e.pointee.touch_id)
        }, unsafe me))
        unsafe group.append(tw_listen(&touch.pointee.events.cancel, { ctx, data in
            guard let ctx = unsafe ctx, let data = unsafe data else { return }
            let s = unsafe Unmanaged<Seat>.fromOpaque(ctx).takeUnretainedValue()
            let e = unsafe data.assumingMemoryBound(to: wlr_touch_cancel_event.self)
            guard unsafe s.touchOrigins.removeValue(forKey: e.pointee.touch_id) != nil else { return }
            unsafe wlr_seat_touch_notify_clear_focus(s.seat, e.pointee.time_msec, e.pointee.touch_id)
        }, unsafe me))
        unsafe group.append(tw_listen(&touch.pointee.events.frame, { ctx, _ in
            guard let ctx = unsafe ctx else { return }
            unsafe wlr_seat_touch_notify_frame(Unmanaged<Seat>.fromOpaque(ctx).takeUnretainedValue().seat)
        }, unsafe me))
        unsafe group.append(tw_listen(&touch.pointee.base.events.destroy, { ctx, data in
            guard let ctx = unsafe ctx, let data = unsafe data else { return }
            guard let t = unsafe wlr_touch_from_input_device(data.assumingMemoryBound(to: wlr_input_device.self)) else { return }
            unsafe Unmanaged<Seat>.fromOpaque(ctx).takeUnretainedValue().forget(device: UnsafeMutableRawPointer(t))
        }, unsafe me))
        unsafe deviceListeners[UnsafeMutableRawPointer(touch)] = unsafe group
        addCapability(UInt32(WL_SEAT_CAPABILITY_TOUCH.rawValue))
    }

    private func layoutPoint(_ fx: Double, _ fy: Double) -> (Double, Double) {
        let b = compositor.layout.bounds
        return (Double(b.x) + fx * Double(b.width), Double(b.y) + fy * Double(b.height))
    }

    private func addCapability(_ cap: UInt32) {
        capabilities |= cap
        unsafe wlr_seat_set_capabilities(seat, capabilities)
    }

    // MARK: - Stand-in devices (tests; what libinput hands a compositor)

    /// A pointer the WindowServer owns. Move it with `tw_stand_in_pointer_move`
    /// (0…1 of the layout) and press with `tw_stand_in_pointer_button`.
    package func addStandInPointer() -> UnsafeMutablePointer<wlr_pointer>? {
        guard let p = unsafe tw_stand_in_pointer_create() else { return nil }
        unsafe standInPointers.append(p)
        unsafe attach(pointer: p)
        return unsafe p
    }

    /// A keyboard with no keymap of its own, as libinput's arrive: it gets
    /// the session's.
    package func addStandInKeyboard() -> UnsafeMutablePointer<wlr_keyboard>? {
        guard let k = unsafe tw_stand_in_keyboard_create() else { return nil }
        unsafe standInKeyboards.append(k)
        unsafe giveKeymap(to: k)
        unsafe attach(keyboard: k)
        return unsafe k
    }

    // MARK: - Keymap

    /// A keyboard that arrived without a keymap (libinput's never have one)
    /// gets one, or keys reach clients as codes nobody can read (ADE §2.70).
    private func giveKeymap(to keyboard: UnsafeMutablePointer<wlr_keyboard>) {
        guard unsafe keyboard.pointee.keymap == nil, let keymap = unsafe Self.compileKeymap(defaults: keyboardDefaults) else { return }
        defer { unsafe xkb_keymap_unref(keymap) }
        _ = unsafe wlr_keyboard_set_keymap(keyboard, keymap)
        unsafe wlr_keyboard_set_repeat_info(keyboard, 25, 600)
    }

    /// The session's layout: `XKB_DEFAULT_*` in the environment wins
    /// (xkbcommon reads it); else `XKBLayout`, `XKBVariant` and `XKBOptions`
    /// in the WindowServer's preferences domain; else xkbcommon's default.
    package static func compileKeymap(defaults: UserDefaults?) -> OpaquePointer? {
        guard let ctx = unsafe xkb_context_new(XKB_CONTEXT_NO_FLAGS) else { return nil }
        defer { unsafe xkb_context_unref(ctx) }
        if unsafe getenv("XKB_DEFAULT_LAYOUT") == nil, let layout = defaults?.string(forKey: "XKBLayout"), !layout.isEmpty {
            let variant = defaults?.string(forKey: "XKBVariant") ?? "", options = defaults?.string(forKey: "XKBOptions") ?? ""
            let km = unsafe layout.withCString { l in
                unsafe variant.withCString { v in
                    unsafe options.withCString { o in
                        var names = unsafe xkb_rule_names(rules: nil, model: nil, layout: l,
                                                   variant: variant.isEmpty ? nil : v,
                                                   options: options.isEmpty ? nil : o)
                        return unsafe xkb_keymap_new_from_names(ctx, &names, XKB_KEYMAP_COMPILE_NO_FLAGS)
                    }
                }
            }
            if let km = unsafe km { return unsafe km }
            ServerLog.say("keyboard: layout \(layout) does not compile; using the default")
        }
        return unsafe xkb_keymap_new_from_names(ctx, nil, XKB_KEYMAP_COMPILE_NO_FLAGS)
    }

    // MARK: - Key bindings (the WindowServer's own few)

    private static let modAlt = UInt32(WLR_MODIFIER_ALT.rawValue), modLogo = UInt32(WLR_MODIFIER_LOGO.rawValue)
    private static let modShift = UInt32(WLR_MODIFIER_SHIFT.rawValue), modCtrl = UInt32(WLR_MODIFIER_CTRL.rawValue)
    private static let symEscape: UInt32 = 0xff1b, symTab: UInt32 = 0xff09, symLeftTab: UInt32 = 0xfe20
    private static let symVT1: UInt32 = 0x1008_FE01

    /// Answer a key ourselves, or say we didn't. A release follows its
    /// press: a client must never see a key come up it never saw go down.
    private func intercept(_ e: UnsafeMutablePointer<wlr_keyboard_key_event>,
                           keyboard: UnsafeMutablePointer<wlr_keyboard>) -> Bool {
        let code = unsafe e.pointee.keycode
        guard unsafe e.pointee.state == WL_KEYBOARD_KEY_STATE_PRESSED else { return consumedKeys.remove(code) != nil }
        guard let state = unsafe keyboard.pointee.xkb_state else { return false }
        var syms: UnsafePointer<xkb_keysym_t>?
        let n = unsafe xkb_state_key_get_syms(state, code + 8, &syms)
        guard n > 0, let syms = unsafe syms else { return false }
        let mods = unsafe wlr_keyboard_get_modifiers(keyboard)
        for i in 0..<Int(n) {
            let sym = unsafe syms[i]
            // Ctrl-Alt-F1…F12 (xkb's XF86Switch_VT_n): a text console. Only
            // with a session to switch; otherwise the key goes on.
            if sym >= Self.symVT1 && sym < Self.symVT1 + 12, compositor.session.changeVT(sym - Self.symVT1 + 1) {
                return consume(code)
            }
            // ⌥⌘-Esc: Force Quit.
            if sym == Self.symEscape, mods & Self.modAlt != 0, mods & Self.modLogo != 0 {
                let app = unsafe focused?.client
                if let onForceQuit = unsafe onForceQuit { unsafe onForceQuit(app) } else { ServerLog.say("Force Quit asked for; no shell to ask yet") }
                return consume(code)
            }
            // F9 (or what was configured): Exposé. Esc puts it back.
            if compositor.exposeKeysyms.contains(sym), mods & (Self.modAlt | Self.modLogo | Self.modCtrl) == 0,
               !compositor.locked {
                compositor.toggleExpose()
                return consume(code)
            }
            if sym == Self.symEscape, compositor.exposeIsOpen {
                compositor.exposeDismiss()
                return consume(code)
            }
            // Esc calls a switching off.
            if sym == Self.symEscape, isSwitching {
                endSwitching(cancelled: true)
                return consume(code)
            }
            // ⌘-Tab and ⌘-⇧-Tab: the application switcher.
            if sym == Self.symTab || sym == Self.symLeftTab, mods & Self.modLogo != 0, mods & (Self.modAlt | Self.modCtrl) == 0 {
                let forward = mods & Self.modShift == 0 && sym == Self.symTab
                if let onApplicationSwitch {
                    if onApplicationSwitch(forward) { isSwitching = true }
                } else {
                    compositor.cycleApplications(forward: forward)
                }
                return consume(code)
            }
            // The front application has no window: its ⌘ keys go to the
            // shell that takes them. (0xffe1…0xffee are the modifiers.)
            if mods & Self.modLogo != 0, !(0xffe1...0xffee).contains(sym), focused == nil, keyboardLayer == nil,
               !compositor.locked {
                var said: UInt32 = 8
                if mods & Self.modShift != 0 { said |= 1 }
                if mods & Self.modCtrl != 0 { said |= 2 }
                if mods & Self.modAlt != 0 { said |= 4 }
                if onWindowlessKey?(sym, said) == true { return consume(code) }
            }
        }
        return false
    }

    /// Exposé came up: no client keeps the pointer.
    func exposeOpened() {
        unsafe wlr_seat_pointer_clear_focus(seat)
        compositor.exposeHover(cursorX, cursorY)
    }

    /// Exposé is going: the pointer goes back to what is under it.
    func exposeClosed() {
        let hit = target(at: cursorX, cursorY)
        updateHover(hit)
        point(at: hit, timeMsec: Self.ms())
    }

    private func consume(_ code: UInt32) -> Bool {
        consumedKeys.insert(code)
        keybindsFired += 1
        return true
    }

    // MARK: - Hit-testing

    package enum Owner { case window(Toplevel), popup(PopupSurface), override(XOverride), layer(LayerSurface), lock }

    @safe // payload pointers belong to the surface/texture owner; a payload is unsafe-typed, so every use of the pointer is marked `unsafe`
    package enum PointerTarget {
        /// A client surface (the leaf of its tree under the point), in its
        /// own coordinates.
        case surface(UnsafeMutablePointer<wlr_surface>, Double, Double, Owner)
        /// The WindowServer's frame around a window, in frame coordinates.
        case frame(Toplevel, FrameMetrics.Region, Double, Double)
    }

    /// What is under (x, y): popups first, then windows front to back, each
    /// window's frame before anything under it.
    package func target(at x: Double, _ y: Double) -> PointerTarget? {
        // Locked: lock surfaces and nothing else.
        if compositor.locked {
            guard let (s, sx, sy) = unsafe compositor.lock?.surface(at: x, y) else { return nil }
            return unsafe .surface(s, sx, sy, .lock)
        }
        for p in compositor.visiblePopupsFrontToBack {
            guard let o = p.origin else { continue }
            if let leaf = unsafe Self.leaf(of: p.surface, x - Double(o.x), y - Double(o.y)) {
                return unsafe .surface(leaf.surface, leaf.x, leaf.y, .popup(p))
            }
        }
        for o in compositor.visibleOverridesFrontToBack {
            if let leaf = unsafe Self.leaf(of: o.surface, x - Double(o.x), y - Double(o.y)) {
                return unsafe .surface(leaf.surface, leaf.x, leaf.y, .override(o))
            }
        }
        if let hit = layerTarget(at: x, y, in: [.overlay, .top]) { return hit }
        for t in compositor.visibleToplevelsFrontToBack {
            if t.decorated && !t.fullscreen {
                let w = t.windowRect
                let fx = x - Double(w.x), fy = y - Double(w.y)
                let region = FrameMetrics.region(at: CGPoint(x: fx, y: fy),
                                                 frameSize: CGSize(width: CGFloat(w.width), height: CGFloat(w.height)))
                switch region {
                case .outside: break
                case .content:
                    if let leaf = unsafe Self.leaf(of: t.surface, x - Double(t.surfaceX), y - Double(t.surfaceY)) {
                        return unsafe .surface(leaf.surface, leaf.x, leaf.y, .window(t))
                    }
                    return .frame(t, .content, fx, fy)
                case .growBox where t.maximized:
                    if let leaf = unsafe Self.leaf(of: t.surface, x - Double(t.surfaceX), y - Double(t.surfaceY)) {
                        return unsafe .surface(leaf.surface, leaf.x, leaf.y, .window(t))
                    }
                default:
                    return .frame(t, region, fx, fy)
                }
                // Beyond the title bar but inside the surface (a client's
                // own shadow or popover margin): the surface decides.
            }
            if let leaf = unsafe Self.leaf(of: t.surface, x - Double(t.surfaceX), y - Double(t.surfaceY)) {
                return unsafe .surface(leaf.surface, leaf.x, leaf.y, .window(t))
            }
        }
        return layerTarget(at: x, y, in: [.bottom, .background])
    }

    private func layerTarget(at x: Double, _ y: Double, in bands: [SceneBand]) -> PointerTarget? {
        for l in compositor.visibleLayers(in: bands) {
            if let leaf = unsafe Self.leaf(of: l.surface, x - Double(l.rect.x), y - Double(l.rect.y)) {
                return unsafe .surface(leaf.surface, leaf.x, leaf.y, .layer(l))
            }
        }
        return nil
    }

    /// The surface in `root`'s tree under a root-local point, in its own
    /// coordinates; wlroots honours each surface's input region.
    static func leaf(of root: UnsafeMutablePointer<wlr_surface>, _ lx: Double, _ ly: Double)
        -> (surface: UnsafeMutablePointer<wlr_surface>, x: Double, y: Double)? {
        var sx = 0.0, sy = 0.0
        guard let s = unsafe wlr_surface_surface_at(root, lx, ly, &sx, &sy) else { return nil }
        return unsafe (s, sx, sy)
    }

    // MARK: - Pointer

    /// A relative device's motion: the delta goes to whoever has the
    /// pointer (relative-pointer), then a constraint decides where the
    /// pointer itself goes.
    private func relativeMotion(_ e: UnsafeMutablePointer<wlr_pointer_motion_event>) {
        let ev = unsafe e.pointee
        unsafe compositor.constraints?.sendRelative(dx: ev.delta_x, dy: ev.delta_y, unaccelDX: ev.unaccel_dx,
                                             unaccelDY: ev.unaccel_dy, timeMsec: ev.time_msec)
        let toX = unsafe cursorX + ev.delta_x, toY = unsafe cursorY + ev.delta_y
        if compositor.moving == nil, compositor.resizing == nil, let c = compositor.constraints {
            guard let (x, y) = c.constrain(fromX: cursorX, fromY: cursorY, toX: toX, toY: toY) else {
                unsafe compositor.idle?.activity(seat: seat)
                unsafe wlr_seat_pointer_notify_frame(seat)
                return
            }
            unsafe moveCursor(to: x, y, timeMsec: ev.time_msec)
        } else {
            unsafe moveCursor(to: toX, toY, timeMsec: ev.time_msec)
        }
    }

    private func moveCursor(to x: Double, _ y: Double, timeMsec: UInt32) {
        (cursorX, cursorY) = compositor.layout.clamp(x, y)
        compositor.stage.noteInput(at: Mono.now())
        unsafe compositor.idle?.activity(seat: seat)
        compositor.hotCornerPointerMoved(cursorX, cursorY)
        defer { compositor.constraints?.refresh() }
        updateCursorNode()
        // Exposé owns the pointer while it is up: it outlines what is under
        // it, and no client hears the motion.
        if compositor.expose != nil {
            unsafe wlr_seat_pointer_clear_focus(seat)
            compositor.exposeHover(cursorX, cursorY)
            return
        }
        // A move or resize owns the pointer: no client hears the motion.
        if compositor.moving != nil {
            compositor.updateMove(cursorX: cursorX, cursorY: cursorY)
            return
        }
        if compositor.resizing != nil {
            compositor.updateResize(cursorX: cursorX, cursorY: cursorY)
            return
        }
        let hit = target(at: cursorX, cursorY)
        if moveHeld(hit, timeMsec: timeMsec) { return }
        updateHover(hit)
        point(at: hit, timeMsec: timeMsec)
        // C6: what the Dock next draws answers this motion over it.
        if case .surface(let s, _, _, .layer(let l))? = hit, l.isDock {
            let now = Mono.now()
            if compositor.stage.replyWatch.mayAwaitPointer(now: now) {
                unsafe compositor.stage.expectReply(from: s, kind: .pointer, inputAt: now)
            }
        }
    }

    /// Motion while a client holds the pointer; false when none does.
    ///
    /// wlroots forgets the held buttons whenever `notify_enter` moves the
    /// focus, and then drops the release as one it never saw. So while a
    /// button is down the focus either stays put (the pressed surface hears
    /// motion beyond its edges) or, once a popup has taken the grab, moves
    /// among that client's surfaces with `wlr_seat_pointer_enter`, which
    /// keeps the buttons: the popup grab's own rule for who may have the
    /// pointer. A drag and drop runs under wlroots' grab, and a lock ends
    /// the hold.
    private func moveHeld(_ hit: PointerTarget?, timeMsec: UInt32) -> Bool {
        guard let held = unsafe held, unsafe seat.pointee.pointer_state.button_count > 0, unsafe seat.pointee.drag == nil,
              !compositor.locked else { return false }
        let state = unsafe seat.pointee.pointer_state
        if unsafe state.grab == state.default_grab, unsafe state.focused_surface == held.surface {
            unsafe wlr_seat_pointer_notify_motion(seat, timeMsec, cursorX - held.x, cursorY - held.y)
        } else if case .surface(let s, let sx, let sy, _)? = hit, unsafe wl_resource_get_client(s.pointee.resource) == held.client {
            unsafe wlr_seat_pointer_enter(seat, s, sx, sy)
            unsafe wlr_seat_pointer_notify_motion(seat, timeMsec, sx, sy)
        } else {
            unsafe wlr_seat_pointer_clear_focus(seat)
        }
        return true
    }

    /// Give the pointer to what is under it.
    private func point(at hit: PointerTarget?, timeMsec: UInt32) {
        switch hit {
        case .surface(let s, let sx, let sy, _)?:
            // `notify_enter` sends enter only when the surface changes: this
            // is the whole of enter and leave, between subsurfaces too.
            unsafe wlr_seat_pointer_notify_enter(seat, s, sx, sy)
            unsafe wlr_seat_pointer_notify_motion(seat, timeMsec, sx, sy)
        case .frame(_, let region, _, _)?:
            // No client owns a frame: whoever had the pointer is told it left.
            unsafe wlr_seat_pointer_clear_focus(seat)
            setCursor(.shape(region == .growBox ? .nwseResize : .default))
        case nil:
            unsafe wlr_seat_pointer_clear_focus(seat)
            setCursor(.shape(.default))
        }
    }

    /// The lights show their symbols while the pointer is over any of them.
    private func updateHover(_ hit: PointerTarget?) {
        var over: Toplevel?
        if case .frame(let t, let region, _, _)? = hit, region == .close || region == .minimize || region == .zoom {
            over = t
        }
        if let old = hoveredFrame, old !== over, pressedLight?.window !== old {
            old.lights = .normal
            compositor.refreshArt(old)
        }
        hoveredFrame = over
        if let t = over, pressedLight == nil, t.lights != .hover {
            t.lights = .hover
            compositor.refreshArt(t)
        }
        if let (t, b) = pressedLight {
            // Pressed and dragged off the light: it shows unpressed until the
            // pointer comes back (and then acts on release).
            let back: FrameArt.Lights = over === t && Self.button(for: hitRegion(hit)) == b ? .pressed(b) : .hover
            if t.lights != back { t.lights = back; compositor.refreshArt(t) }
        }
    }

    /// The last button came up: the pointer goes to what it is over now,
    /// without waiting for it to move.
    private func endHold(timeMsec: UInt32) {
        guard unsafe seat.pointee.pointer_state.button_count == 0 else { return }
        unsafe held = nil
        let hit = target(at: cursorX, cursorY)
        updateHover(hit)
        point(at: hit, timeMsec: timeMsec)
    }

    private func hitRegion(_ hit: PointerTarget?) -> FrameMetrics.Region? {
        if case .frame(_, let r, _, _)? = hit { return r }
        return nil
    }

    private static func button(for region: FrameMetrics.Region?) -> FrameArt.Button? {
        switch region {
        case .close?: .close
        case .minimize?: .minimize
        case .zoom?: .zoom
        default: nil
        }
    }

    private func button(_ button: UInt32, state: wl_pointer_button_state, timeMsec: UInt32) {
        compositor.stage.noteInput(at: Mono.now())
        unsafe compositor.idle?.activity(seat: seat)
        let pressed = state == WL_POINTER_BUTTON_STATE_PRESSED
        // Exposé takes the click: it picks a window or puts them all back.
        if compositor.expose != nil {
            if pressed { compositor.exposeClick(cursorX, cursorY) }
            return
        }
        if pressed { unansweredInputAt = Mono.now() }
        if !pressed, compositor.moving != nil || compositor.resizing != nil {
            compositor.endMove()
            compositor.endResize()
            _ = unsafe wlr_seat_pointer_notify_button(seat, timeMsec, button, state)
            endHold(timeMsec: timeMsec)
            return
        }
        let hit = target(at: cursorX, cursorY)
        if !pressed, let (t, b) = pressedLight {
            pressedLight = nil
            let over = hitRegion(hit)
            t.lights = Self.button(for: over) != nil && { if case .frame(let w, _, _, _)? = hit { return w === t }; return false }()
                ? .hover : .normal
            compositor.refreshArt(t)
            if case .frame(let w, _, _, _)? = hit, w === t, Self.button(for: over) == b { perform(b, on: t) }
            return
        }
        // While a client holds the pointer every button is that client's,
        // over a frame or nothing too: no window moves under a held button
        // (under a popup's grab, a release over no surface of the client's
        // dismisses its popups).
        if unsafe held != nil, unsafe seat.pointee.pointer_state.button_count > 0 {
            _ = unsafe wlr_seat_pointer_notify_button(seat, timeMsec, button, state)
            endHold(timeMsec: timeMsec)
            return
        }
        switch hit {
        case .frame(let t, let region, _, _)?:
            guard pressed else { return }
            // With a menu open, a press outside it only dismisses it. No
            // client owns a frame, so the popup's grab never hears this one.
            if unsafe seat.pointee.pointer_state.grab != seat.pointee.pointer_state.default_grab, unsafe seat.pointee.drag == nil {
                unsafe wlr_seat_pointer_end_grab(seat)
                return
            }
            frameClicks += 1
            focus(t)
            switch region {
            case .close, .minimize, .zoom:
                if let b = Self.button(for: region) {
                    pressedLight = (t, b)
                    t.lights = .pressed(b)
                    compositor.refreshArt(t)
                }
            case .titleBar: compositor.beginMove(t)
            case .growBox:
                compositor.beginResize(t, edges: UInt32(WLR_EDGE_BOTTOM.rawValue | WLR_EDGE_RIGHT.rawValue))
            case .content, .outside: break
            }
        case .surface(let surface, let sx, let sy, let owner)?:
            // Outside the client whose menu is open the grab holds the
            // pointer off every surface: the press only dismisses the menu
            // (wlroots ends the grab), as on a frame. Nothing comes forward.
            let dismissing = unsafe seat.pointee.pointer_state.grab != seat.pointee.pointer_state.default_grab
                && seat.pointee.pointer_state.focused_surface == nil
            // Focus first, so the client gets the press already active.
            if pressed, !dismissing {
                switch owner {
                case .window(let t): focus(t)
                case .layer(let l) where l.takesKeyboardOnClick: giveKeyboard(to: l)
                default: break
                }
            }
            _ = unsafe wlr_seat_pointer_notify_button(seat, timeMsec, button, state)
            if pressed, unsafe seat.pointee.pointer_state.button_count == 1,
               unsafe seat.pointee.pointer_state.focused_surface == surface {
                unsafe held = unsafe (wl_resource_get_client(surface.pointee.resource), surface, cursorX - sx, cursorY - sy)
            }
        case nil:
            _ = unsafe wlr_seat_pointer_notify_button(seat, timeMsec, button, state)
        }
    }

    private func perform(_ b: FrameArt.Button, on t: Toplevel) {
        switch b {
        case .close: t.sendClose()
        case .minimize: compositor.setMinimized(t, true)
        case .zoom: compositor.setMaximized(t, !t.maximized)
        }
    }

    // MARK: - Focus

    /// Make `t` the active window: raised (that one window, as a click
    /// raises), told it is activated, and given the keyboard.
    package func focus(_ t: Toplevel) {
        // Under the lock nothing behind it may take the keyboard (§2.106).
        guard !compositor.locked else { return }
        // A window with a sheet hanging from it is modal to it: the sheet gets what it would have.
        if let sheet = compositor.sheet(of: t), sheet !== t { focus(sheet); return }
        compositor.raise(t)
        deskBeforeMenu = nil
        guard focused !== t else {
            // The active window clicked while an on-demand layer (the menu
            // bar) had the keyboard: the keyboard comes back to it.
            if keyboardLayer != nil, windowsTakeKeyboard { keyboardLayer = nil; unsafe enterKeyboard(t.surface) }
            return
        }
        // A shell window remembers what was in front; between two of them
        // that stays.
        if !compositor.isShellWindow(t) {
            compositor.behindShell = 0
        } else if compositor.behindShell == 0 {
            compositor.behindShell = compositor.frontApplication
        }
        let old = focused
        focused = t
        compositor.windowlessFront = 0
        if let old {
            old.setActivated(false)
            compositor.refreshArt(old)
        }
        t.setActivated(true)
        compositor.refreshArt(t)
        if windowsTakeKeyboard { keyboardLayer = nil; unsafe enterKeyboard(t.surface) }
        compositor.focusChanged()
        compositor.constraints?.refresh()
    }

    // MARK: - Layers, and the lock

    /// When the last button or key went down, until a menu has answered it.
    private var unansweredInputAt: UInt64 = 0

    /// The press or key a menu now opening answers, once: nil when there has
    /// been none since the last menu, or only a stale one (a second).
    func takeUnansweredInput() -> UInt64? {
        let at = unansweredInputAt
        unansweredInputAt = 0
        return at != 0 && Mono.now() &- at < 1_000_000_000 ? at : nil
    }

    /// The layer surface with the keyboard (a clicked menu bar, an exclusive
    /// overlay), if one has it.
    package private(set) weak var keyboardLayer: LayerSurface?

    /// The desktop (a background layer) that had the keyboard when a bar or
    /// another layer above took it: a menu closed gives it back there.
    private weak var deskBeforeMenu: LayerSurface?

    private func remember(before l: LayerSurface) {
        if l.layer == 0 || keyboardLayer == nil {
            deskBeforeMenu = nil
        } else if let old = keyboardLayer, old.layer == 0 {
            deskBeforeMenu = old
        }
    }

    /// The desktop with the keyboard, if it is `client`'s.
    func desktopKeyboard(of client: OpaquePointer?) -> LayerSurface? {
        guard let l = keyboardLayer, l.layer == 0, unsafe wl_resource_get_client(l.surface.pointee.resource) == client
        else { return nil }
        return l
    }

    /// The desktop that keeps the keyboard while a window is made active.
    private weak var kept: LayerSurface?

    /// Do `work`, which may make a window active, with the keyboard left on
    /// `desktop` (nil for nothing to keep).
    func keeping(_ desktop: LayerSurface?, while work: () -> Void) {
        kept = desktop
        work()
        kept = nil
    }

    /// Whether a window made active is given the keyboard: not from an
    /// exclusive layer (a lock-like overlay), nor from a desktop kept.
    private var windowsTakeKeyboard: Bool {
        guard let l = keyboardLayer else { return true }
        return !l.wantsExclusiveKeyboard && l !== kept
    }

    package func giveKeyboard(to l: LayerSurface) {
        guard !compositor.locked, keyboardLayer !== l else { return }
        remember(before: l)
        keyboardLayer = l
        unsafe enterKeyboard(l.surface)
    }

    /// A layer surface opened a menu (a popup with a grab): it has the
    /// keyboard while any is open, whether or not it takes it on a click.
    /// `wlr_seat_keyboard_enter` goes past the popup's keyboard grab, which
    /// ignores the ordinary call.
    func menuOpened(on l: LayerSurface) {
        guard !compositor.locked, !(keyboardLayer?.wantsExclusiveKeyboard ?? false) else { return }
        remember(before: l)
        keyboardLayer = l
        unsafe enterKeyboardPastGrabs(l.surface)
    }

    /// Its last menu went: the keyboard goes back to the active window.
    func menusClosed(on l: LayerSurface) {
        // The lock closes menus: the bar must not get the keyboard back
        // when it lifts.
        if compositor.locked {
            deskBeforeMenu = nil
            if keyboardLayer === l, !l.wantsExclusiveKeyboard { keyboardLayer = nil }
            return
        }
        guard !l.wantsExclusiveKeyboard,
              unsafe keyboardLayer === l || seat.pointee.keyboard_state.focused_surface == l.surface else { return }
        keyboardLayer = nil
        if let desk = deskBeforeMenu, desk.mapped {
            deskBeforeMenu = nil
            keyboardLayer = desk
            unsafe enterKeyboardPastGrabs(desk.surface)
        } else if let t = focused {
            unsafe enterKeyboardPastGrabs(t.surface)
        } else {
            unsafe wlr_seat_keyboard_clear_focus(seat)
        }
    }

    private func enterKeyboardPastGrabs(_ s: UnsafeMutablePointer<wlr_surface>) {
        guard let kbd = unsafe wlr_seat_get_keyboard(seat) else { return }
        unsafe wlr_seat_keyboard_enter(seat, s, &kbd.pointee.keycodes.0, kbd.pointee.num_keycodes, &kbd.pointee.modifiers)
    }

    /// A layer surface went: the keyboard goes back to the active window.
    func layerGone(_ l: LayerSurface) {
        // A bar gone with its menu open gives nothing back.
        if keyboardLayer === l || deskBeforeMenu === l { deskBeforeMenu = nil }
        guard keyboardLayer === l else { return }
        keyboardLayer = nil
        if compositor.locked { return }
        if let t = focused { unsafe enterKeyboard(t.surface) } else { unsafe wlr_seat_keyboard_notify_clear_focus(seat) }
    }

    /// Locked: nobody behind the lock keeps the pointer or the keys.
    /// The seat was taken away (a VT switch): the devices are closed and
    /// every release of what is held happens elsewhere. A key whose press the
    /// WindowServer took (Ctrl-Alt-F2 itself) never comes up here, a button
    /// never comes up, and the switcher would wait for a ⌘ nobody lets go.
    func sessionPaused() {
        endSwitching(cancelled: true)
        consumedKeys.removeAll()
        pressedLight = nil
        hoveredFrame = nil
        unsafe held = nil
        touchOrigins.removeAll()
    }

    /// The seat is back. libinput hands the keyboards over again (each one
    /// announced as a new device, no key down); the focused client is told no
    /// modifier is held, or the Ctrl and Alt of the switch itself would stay
    /// down in it.
    func sessionResumed() {
        clearModifiersSeenByClients()
    }

    /// A new keyboard has nothing held: say so to whoever has the keys.
    func clearModifiersSeenByClients() {
        guard unsafe wlr_seat_get_keyboard(seat) != nil else { return }
        var none = unsafe wlr_keyboard_modifiers()
        unsafe wlr_seat_keyboard_notify_modifiers(seat, &none)
    }


    /// Keys whose release the WindowServer will swallow (witness).
    package var consumedKeyCount: Int { consumedKeys.count }

    func sessionLocked() {
        endSwitching(cancelled: true)
        pressedLight = nil
        hoveredFrame = nil
        unsafe held = nil
        unsafe wlr_seat_pointer_clear_focus(seat)
        unsafe wlr_seat_keyboard_notify_clear_focus(seat)
        if let s = unsafe compositor.lock?.firstMapped { unsafe enterKeyboard(s) }
    }

    /// A lock surface drew: it gets the keyboard if no lock surface has it.
    func lockSurfaceCommitted(_ s: UnsafeMutablePointer<wlr_surface>) {
        guard compositor.locked else { return }
        let has = unsafe seat.pointee.keyboard_state.focused_surface
        if unsafe has == nil || has.map({ f in !(compositor.lock?.surfaces.contains { unsafe $0.surface == f } ?? false) }) == true {
            unsafe enterKeyboard(s)
        }
        if unsafe seat.pointee.pointer_state.focused_surface == nil, let (ls, sx, sy) = unsafe compositor.lock?.surface(at: cursorX, cursorY) {
            unsafe wlr_seat_pointer_notify_enter(seat, ls, sx, sy)
        }
    }

    /// Unlocked: the keyboard goes back where it was.
    func sessionUnlocked() {
        unsafe wlr_seat_pointer_clear_focus(seat)
        if let l = keyboardLayer { unsafe enterKeyboard(l.surface) } else if let t = focused { unsafe enterKeyboard(t.surface) } else {
            unsafe wlr_seat_keyboard_notify_clear_focus(seat)
        }
    }

    private func enterKeyboard(_ s: UnsafeMutablePointer<wlr_surface>) {
        guard let kbd = unsafe wlr_seat_get_keyboard(seat) else { return }
        unsafe wlr_seat_keyboard_notify_enter(seat, s, &kbd.pointee.keycodes.0, kbd.pointee.num_keycodes, &kbd.pointee.modifiers)
    }

    /// The topmost visible window, or nobody.
    package func focusTopmost() {
        compositor.windowlessFront = 0
        // An application's window before one of the shell's.
        let visible = compositor.visibleToplevelsFrontToBack
        if let t = visible.first(where: { !compositor.isShellWindow($0) }) ?? visible.first {
            if t === focused { compositor.focusChanged(); return }
            focus(t)
        } else {
            compositor.behindShell = 0
            if let old = focused {
                focused = nil
                old.setActivated(false)
                compositor.refreshArt(old)
            }
            if keyboardLayer == nil, !compositor.locked { unsafe wlr_seat_keyboard_notify_clear_focus(seat) }
            compositor.focusChanged()
        }
    }

    /// The active window left the screen, closed or minimised. Jaguar's
    /// order: the application's own next window; else the application stays
    /// in front with none, if it can; else the next window.
    package func focusedWindowLeft(_ t: Toplevel) {
        if compositor.isShellWindow(t) { return shellWindowLeft(t) }
        if let next = compositor.visibleToplevelsFrontToBack.first(where: { $0.app == t.app && $0 !== t }) {
            // Closed or minimised with the keys on the desktop (⌘W after a
            // press there): they stay, or the next window's selection would
            // be what the next command takes.
            // So too with a menu open over the desktop, whose closing and the
            // window's may come in either order.
            let desk = deskBeforeMenu
            let holder = keyboardLayer.flatMap { $0.layer == 0 || desk != nil ? $0 : nil }
            keeping(holder) { focus(next) }
            if holder != nil { deskBeforeMenu = desk }
        } else if compositor.staysInFront(app: t.app) {
            leaveInFront(app: t.app, from: t)
        } else {
            focusTopmost()
        }
    }

    /// A shell window left: another of the shell's, else back to the
    /// application it was in front of, window or none.
    private func shellWindowLeft(_ t: Toplevel) {
        if let other = compositor.visibleToplevelsFrontToBack
            .first(where: { $0 !== t && compositor.isShellWindow($0) }) {
            return focus(other)
        }
        let app = compositor.appBehindShell()
        compositor.behindShell = 0
        if let next = compositor.visibleToplevelsFrontToBack.first(where: { $0.app == app && $0 !== t }) {
            focus(next)
        } else if app != 0, compositor.staysInFront(app: app) {
            leaveInFront(app: app, from: t)
        } else {
            focusTopmost()
        }
    }

    /// The shell asked for an application that has no window on screen.
    func bringForwardWithNoWindow(app: UInt32) {
        guard !compositor.locked else { return }
        compositor.behindShell = 0
        // A desktop gives the keyboard up, or its keys would be taken for the
        // application's, whose ⌘ keys go to the bar. Not the one kept.
        if kept == nil || keyboardLayer !== kept {
            deskBeforeMenu = nil
            if keyboardLayer?.layer == 0 { keyboardLayer = nil }
        }
        leaveInFront(app: app, from: focused)
    }

    /// `app` is in front with no window active; `t` was.
    private func leaveInFront(app: UInt32, from t: Toplevel?) {
        if let t, focused === t {
            t.setActivated(false)
            compositor.refreshArt(t)
        }
        focused = nil
        compositor.windowlessFront = app
        if keyboardLayer == nil, !compositor.locked { unsafe wlr_seat_keyboard_notify_clear_focus(seat) }
        compositor.focusChanged()
    }

    /// A window unmapped or went: nothing may still point at it.
    func toplevelGone(_ t: Toplevel) {
        if pressedLight?.window === t { pressedLight = nil }
        if hoveredFrame === t { hoveredFrame = nil }
        if focused === t {
            focused = nil
            focusedWindowLeft(t)
        }
    }

    // MARK: - The pointer's picture

    package func setCursor(_ image: CursorImage) {
        if image != .client { dropCursorSurface() }
        guard cursorImage != image || image == .client else { return }
        cursorImage = image
        updateCursorNode(rebuild: true)
    }

    private func setCursor(surface: UnsafeMutablePointer<wlr_surface>, hotX: Int32, hotY: Int32) {
        if unsafe surface != cursorSurface {
            dropCursorSurface()
            unsafe cursorSurface = unsafe surface
            let me = unsafe Unmanaged.passUnretained(self).toOpaque()
            unsafe cursorSurfaceListeners.append(tw_listen(&surface.pointee.events.destroy, { ctx, _ in
                guard let ctx = unsafe ctx else { return }
                unsafe Unmanaged<Seat>.fromOpaque(ctx).takeUnretainedValue().setCursor(.shape(.default))
            }, unsafe me))
            // An attach offset moves the hotspot the other way.
            unsafe cursorSurfaceListeners.append(tw_listen(&surface.pointee.events.commit, { ctx, _ in
                guard let ctx = unsafe ctx else { return }
                let s = unsafe Unmanaged<Seat>.fromOpaque(ctx).takeUnretainedValue()
                guard let cs = unsafe s.cursorSurface else { return }
                unsafe s.cursorHotX -= cs.pointee.current.dx
                unsafe s.cursorHotY -= cs.pointee.current.dy
                s.updateCursorNode()
            }, unsafe me))
        }
        cursorHotX = hotX; cursorHotY = hotY
        cursorImage = .client
        updateCursorNode(rebuild: true)
    }

    private func dropCursorSurface() {
        for unsafe l in unsafe cursorSurfaceListeners { unsafe tw_listener_free(l) }
        unsafe cursorSurfaceListeners = unsafe []
        unsafe cursorSurface = nil
    }

    /// The pointer node: the theme's picture, the client's surface, or none,
    /// at the pointer less its hotspot.
    private func updateCursorNode(rebuild: Bool = false) {
        let stage = compositor.stage
        if rebuild || cursorNode == nil {
            if let n = cursorNode { stage.remove(n) }
            cursorNode = nil
            switch cursorImage {
            case .hidden: break
            case .client:
                if let s = unsafe cursorSurface { cursorNode = unsafe stage.add(.surface(s), band: .cursor, x: 0, y: 0) }
            case .shape(let shape):
                if let p = compositor.art.pointer(shape, scale: compositor.scale) {
                    cursorNode = unsafe stage.add(.texture(p.texture), band: .cursor, x: 0, y: 0, width: p.size, height: p.size)
                }
            }
        }
        guard let n = cursorNode else { return }
        let cx = Int32(cursorX.rounded(.down)), cy = Int32(cursorY.rounded(.down))
        switch cursorImage {
        case .client: stage.move(n, x: cx - cursorHotX, y: cy - cursorHotY)
        case .shape(let shape):
            if let p = compositor.art.pointer(shape, scale: compositor.scale) { stage.move(n, x: cx - p.hotX, y: cy - p.hotY) }
        case .hidden: break
        }
        if let d = dragIconNode { stage.move(d, x: cx, y: cy) }
    }

    /// The theme's pointer is a texture of a renderer that is going.
    func dropCursorPicture() {
        if case .shape = cursorImage, let n = cursorNode {
            compositor.stage.remove(n)
            cursorNode = nil
        }
    }

    func redrawCursorPicture() { updateCursorNode() }

    private func startDragIcon(_ icon: UnsafeMutablePointer<wlr_drag_icon>?) {
        guard let icon = unsafe icon, let s = unsafe icon.pointee.surface else { return }
        let cx = Int32(cursorX.rounded(.down)), cy = Int32(cursorY.rounded(.down))
        dragIconNode = unsafe compositor.stage.add(.surface(s), band: .cursor, x: cx, y: cy)
        unsafe dragIconListener = unsafe tw_listen(&icon.pointee.events.destroy, { ctx, _ in
            guard let ctx = unsafe ctx else { return }
            let seat = unsafe Unmanaged<Seat>.fromOpaque(ctx).takeUnretainedValue()
            if let n = seat.dragIconNode { seat.compositor.stage.remove(n) }
            seat.dragIconNode = nil
            unsafe tw_listener_free(seat.dragIconListener)
            unsafe seat.dragIconListener = nil
        }, unsafe Unmanaged.passUnretained(self).toOpaque())
    }
}
