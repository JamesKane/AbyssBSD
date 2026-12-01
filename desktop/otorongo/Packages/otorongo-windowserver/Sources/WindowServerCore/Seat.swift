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

package final class Seat {
    package let seat: UnsafeMutablePointer<wlr_seat>
    private unowned let compositor: Compositor
    private var listeners: [UnsafeMutablePointer<tw_listener>?] = []
    /// Listeners that belong to one input device: freed when it goes, or
    /// wlroots asserts on a destroy signal still listened to (ADE §2.41).
    private var deviceListeners: [UnsafeMutableRawPointer: [UnsafeMutablePointer<tw_listener>?]] = [:]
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
    private var cursorSurfaceListeners: [UnsafeMutablePointer<tw_listener>?] = []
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

    private var standInPointers: [UnsafeMutablePointer<wlr_pointer>] = []
    private var standInKeyboards: [UnsafeMutablePointer<wlr_keyboard>] = []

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
        let display = compositor.session.display
        guard let s = wlr_seat_create(display, "seat0") else { throw .noGlobal("wl_seat") }
        seat = s
        compositor.seat = self
        // A Jaguar machine always has a keyboard and a mouse: offer both from
        // the start, so every client binds wl_pointer and wl_keyboard as it
        // connects. Were the capabilities offered only when a device first
        // appears, the first keys of a keyboard plugged in later (a virtual
        // one, a USB one) would reach a client that has not yet asked for its
        // wl_keyboard, and be lost (PHASE3 P3.9: the jail's sample tests).
        addCapability(UInt32(WL_SEAT_CAPABILITY_POINTER.rawValue) | UInt32(WL_SEAT_CAPABILITY_KEYBOARD.rawValue))

        let me = Unmanaged.passUnretained(self).toOpaque()
        listeners.append(tw_listen(&compositor.session.backend.pointee.events.new_input, { ctx, data in
            guard let ctx, let data else { return }
            Unmanaged<Seat>.fromOpaque(ctx).takeUnretainedValue().attach(device: data.assumingMemoryBound(to: wlr_input_device.self))
        }, me))
        for d in compositor.session.takeStartupInputs() { attach(device: d) }

        // Virtual devices: how a test harness or an on-screen keyboard drives
        // the seat as a person would.
        guard let vp = wlr_virtual_pointer_manager_v1_create(display) else { throw .noGlobal("zwlr_virtual_pointer_manager_v1") }
        listeners.append(tw_listen(&vp.pointee.events.new_virtual_pointer, { ctx, data in
            guard let ctx, let data else { return }
            let ev = data.assumingMemoryBound(to: wlr_virtual_pointer_v1_new_pointer_event.self)
            guard let p = ev.pointee.new_pointer else { return }
            Unmanaged<Seat>.fromOpaque(ctx).takeUnretainedValue().attach(pointer: &p.pointee.pointer)
        }, me))
        guard let vk = wlr_virtual_keyboard_manager_v1_create(display) else { throw .noGlobal("zwp_virtual_keyboard_manager_v1") }
        listeners.append(tw_listen(&vk.pointee.events.new_virtual_keyboard, { ctx, data in
            guard let ctx, let data else { return }
            let k = data.assumingMemoryBound(to: wlr_virtual_keyboard_v1.self)
            Unmanaged<Seat>.fromOpaque(ctx).takeUnretainedValue().attach(keyboard: &k.pointee.keyboard)
        }, me))

        // The clipboard and the primary selection: wlroots checks the serial;
        // the compositor has to accept, or every copy goes nowhere.
        listeners.append(tw_listen(&s.pointee.events.request_set_selection, { ctx, data in
            guard let ctx, let data else { return }
            let seat = Unmanaged<Seat>.fromOpaque(ctx).takeUnretainedValue()
            let ev = data.assumingMemoryBound(to: wlr_seat_request_set_selection_event.self)
            wlr_seat_set_selection(seat.seat, ev.pointee.source, ev.pointee.serial)
            seat.selectionsAccepted += 1
        }, me))
        listeners.append(tw_listen(&s.pointee.events.request_set_primary_selection, { ctx, data in
            guard let ctx, let data else { return }
            let seat = Unmanaged<Seat>.fromOpaque(ctx).takeUnretainedValue()
            let ev = data.assumingMemoryBound(to: wlr_seat_request_set_primary_selection_event.self)
            wlr_seat_set_primary_selection(seat.seat, ev.pointee.source, ev.pointee.serial)
            seat.primarySelectionsAccepted += 1
        }, me))
        // Drag and drop: only from a press the client really received.
        listeners.append(tw_listen(&s.pointee.events.request_start_drag, { ctx, data in
            guard let ctx, let data else { return }
            let seat = Unmanaged<Seat>.fromOpaque(ctx).takeUnretainedValue()
            let ev = data.assumingMemoryBound(to: wlr_seat_request_start_drag_event.self)
            guard let drag = ev.pointee.drag else { return }
            if wlr_seat_validate_pointer_grab_serial(seat.seat, ev.pointee.origin, ev.pointee.serial) {
                wlr_seat_start_pointer_drag(seat.seat, drag, ev.pointee.serial)
            } else if let src = drag.pointee.source {
                wlr_data_source_destroy(src)
            }
        }, me))
        listeners.append(tw_listen(&s.pointee.events.start_drag, { ctx, data in
            guard let ctx, let data else { return }
            let seat = Unmanaged<Seat>.fromOpaque(ctx).takeUnretainedValue()
            seat.dragsStarted += 1
            seat.startDragIcon(data.assumingMemoryBound(to: wlr_drag.self).pointee.icon)
        }, me))
        // The pointer's picture: a client may set it only while it has the
        // pointer, or a window behind could change the cursor over another.
        listeners.append(tw_listen(&s.pointee.events.request_set_cursor, { ctx, data in
            guard let ctx, let data else { return }
            let seat = Unmanaged<Seat>.fromOpaque(ctx).takeUnretainedValue()
            let ev = data.assumingMemoryBound(to: wlr_seat_pointer_request_set_cursor_event.self)
            guard ev.pointee.seat_client == seat.seat.pointee.pointer_state.focused_client else {
                seat.cursorRefused += 1
                return
            }
            seat.cursorRequests += 1
            if let surface = ev.pointee.surface {
                seat.setCursor(surface: surface, hotX: ev.pointee.hotspot_x, hotY: ev.pointee.hotspot_y)
            } else {
                seat.setCursor(.hidden)
            }
        }, me))
        if let shapes = wlr_cursor_shape_manager_v1_create(display, 1) {
            listeners.append(tw_listen(&shapes.pointee.events.request_set_shape, { ctx, data in
                guard let ctx, let data else { return }
                let seat = Unmanaged<Seat>.fromOpaque(ctx).takeUnretainedValue()
                let ev = data.assumingMemoryBound(to: wlr_cursor_shape_manager_v1_request_set_shape_event.self)
                guard ev.pointee.device_type == WLR_CURSOR_SHAPE_MANAGER_V1_DEVICE_TYPE_POINTER,
                      ev.pointee.seat_client == seat.seat.pointee.pointer_state.focused_client,
                      let name = wlr_cursor_shape_v1_name(ev.pointee.shape) else {
                    seat.cursorRefused += 1
                    return
                }
                seat.cursorRequests += 1
                // A shape the theme doesn't draw shows the arrow.
                seat.setCursor(.shape(PointerArt.Shape(rawValue: String(cString: name)) ?? .default))
            }, me))
        }
        listeners.append(tw_listen(&s.pointee.pointer_state.events.focus_change, { ctx, data in
            guard let ctx, let data else { return }
            let seat = Unmanaged<Seat>.fromOpaque(ctx).takeUnretainedValue()
            let ev = data.assumingMemoryBound(to: wlr_seat_pointer_focus_change_event.self)
            if ev.pointee.old_surface != ev.pointee.new_surface { seat.setCursor(.shape(.default)) }
        }, me))
        updateCursorNode()
    }

    deinit {
        for l in listeners { tw_listener_free(l) }
        for l in cursorSurfaceListeners { tw_listener_free(l) }
        tw_listener_free(dragIconListener)
        for group in deviceListeners.values { for l in group { tw_listener_free(l) } }
        deviceListeners = [:]
        for p in standInPointers { tw_stand_in_pointer_destroy(p) }
        for k in standInKeyboards { tw_stand_in_keyboard_destroy(k) }
    }

    private static func ms() -> UInt32 { UInt32(truncatingIfNeeded: Mono.now() / 1_000_000) }

    // MARK: - Devices

    private func forget(device: UnsafeMutableRawPointer) {
        guard let group = deviceListeners.removeValue(forKey: device) else { return }
        for l in group { tw_listener_free(l) }
    }

    private func attach(device: UnsafeMutablePointer<wlr_input_device>) {
        switch device.pointee.type {
        case WLR_INPUT_DEVICE_POINTER:
            if let p = wlr_pointer_from_input_device(device) { attach(pointer: p) }
        case WLR_INPUT_DEVICE_KEYBOARD:
            if let k = wlr_keyboard_from_input_device(device) {
                // Before attaching: setting the seat's keyboard is what sends
                // clients the keymap.
                giveKeymap(to: k)
                attach(keyboard: k)
            }
        case WLR_INPUT_DEVICE_TOUCH:
            if let t = wlr_touch_from_input_device(device) { attach(touch: t) }
        default:
            break
        }
    }

    private func attach(pointer: UnsafeMutablePointer<wlr_pointer>) {
        let me = Unmanaged.passUnretained(self).toOpaque()
        var group: [UnsafeMutablePointer<tw_listener>?] = []
        group.append(tw_listen(&pointer.pointee.events.motion_absolute, { ctx, data in
            guard let ctx, let data else { return }
            let s = Unmanaged<Seat>.fromOpaque(ctx).takeUnretainedValue()
            let e = data.assumingMemoryBound(to: wlr_pointer_motion_absolute_event.self)
            // Absolute devices span the whole layout, 0…1.
            let b = s.compositor.layout.bounds
            s.moveCursor(to: Double(b.x) + e.pointee.x * Double(b.width), Double(b.y) + e.pointee.y * Double(b.height),
                         timeMsec: e.pointee.time_msec)
        }, me))
        group.append(tw_listen(&pointer.pointee.events.motion, { ctx, data in
            guard let ctx, let data else { return }
            let s = Unmanaged<Seat>.fromOpaque(ctx).takeUnretainedValue()
            let e = data.assumingMemoryBound(to: wlr_pointer_motion_event.self)
            s.relativeMotion(e)
        }, me))
        group.append(tw_listen(&pointer.pointee.events.button, { ctx, data in
            guard let ctx, let data else { return }
            let s = Unmanaged<Seat>.fromOpaque(ctx).takeUnretainedValue()
            let e = data.assumingMemoryBound(to: wlr_pointer_button_event.self)
            s.button(e.pointee.button, state: e.pointee.state, timeMsec: e.pointee.time_msec)
        }, me))
        group.append(tw_listen(&pointer.pointee.events.axis, { ctx, data in
            guard let ctx, let data else { return }
            let s = Unmanaged<Seat>.fromOpaque(ctx).takeUnretainedValue()
            let e = data.assumingMemoryBound(to: wlr_pointer_axis_event.self)
            wlr_seat_pointer_notify_axis(s.seat, e.pointee.time_msec, e.pointee.orientation, e.pointee.delta,
                                         e.pointee.delta_discrete, e.pointee.source, e.pointee.relative_direction)
        }, me))
        group.append(tw_listen(&pointer.pointee.events.frame, { ctx, _ in
            guard let ctx else { return }
            wlr_seat_pointer_notify_frame(Unmanaged<Seat>.fromOpaque(ctx).takeUnretainedValue().seat)
        }, me))
        group.append(tw_listen(&pointer.pointee.base.events.destroy, { ctx, data in
            guard let ctx, let data else { return }
            guard let p = wlr_pointer_from_input_device(data.assumingMemoryBound(to: wlr_input_device.self)) else { return }
            Unmanaged<Seat>.fromOpaque(ctx).takeUnretainedValue().forget(device: UnsafeMutableRawPointer(p))
        }, me))
        deviceListeners[UnsafeMutableRawPointer(pointer)] = group
        addCapability(UInt32(WL_SEAT_CAPABILITY_POINTER.rawValue))
    }

    private func attach(keyboard: UnsafeMutablePointer<wlr_keyboard>) {
        let me = Unmanaged.passUnretained(self).toOpaque()
        var group: [UnsafeMutablePointer<tw_listener>?] = []
        group.append(tw_listen(&keyboard.pointee.events.key, { ctx, data in
            guard let ctx, let data else { return }
            let s = Unmanaged<Seat>.fromOpaque(ctx).takeUnretainedValue()
            let e = data.assumingMemoryBound(to: wlr_keyboard_key_event.self)
            s.compositor.stage.noteInput(at: Mono.now())
            if e.pointee.state == WL_KEYBOARD_KEY_STATE_PRESSED { s.unansweredInputAt = Mono.now() }
            s.compositor.idle?.activity(seat: s.seat)
            // The WindowServer hears it first: after this line the focused
            // client has it and the WindowServer never sees it again.
            if let kbd = wlr_seat_get_keyboard(s.seat), s.intercept(e, keyboard: kbd) { return }
            wlr_seat_keyboard_notify_key(s.seat, e.pointee.time_msec, e.pointee.keycode, UInt32(e.pointee.state.rawValue))
        }, me))
        group.append(tw_listen(&keyboard.pointee.events.modifiers, { ctx, data in
            guard let ctx, let data else { return }
            let s = Unmanaged<Seat>.fromOpaque(ctx).takeUnretainedValue()
            let kbd = data.assumingMemoryBound(to: wlr_keyboard.self)
            if wlr_keyboard_get_modifiers(kbd) & Seat.modLogo == 0 { s.endSwitching(cancelled: false) }
            wlr_seat_keyboard_notify_modifiers(s.seat, &kbd.pointee.modifiers)
        }, me))
        group.append(tw_listen(&keyboard.pointee.base.events.destroy, { ctx, data in
            guard let ctx, let data else { return }
            guard let k = wlr_keyboard_from_input_device(data.assumingMemoryBound(to: wlr_input_device.self)) else { return }
            Unmanaged<Seat>.fromOpaque(ctx).takeUnretainedValue().forget(device: UnsafeMutableRawPointer(k))
        }, me))
        deviceListeners[UnsafeMutableRawPointer(keyboard)] = group
        wlr_seat_set_keyboard(seat, keyboard)
        addCapability(UInt32(WL_SEAT_CAPABILITY_KEYBOARD.rawValue))
        // Whoever was to have the keys before any keyboard existed is told
        // now (ADE P9.2): a layer surface with an open menu, else the window.
        if let l = keyboardLayer { enterKeyboardPastGrabs(l.surface) } else if let t = focused { enterKeyboard(t.surface) }
    }

    private func attach(touch: UnsafeMutablePointer<wlr_touch>) {
        let me = Unmanaged.passUnretained(self).toOpaque()
        var group: [UnsafeMutablePointer<tw_listener>?] = []
        group.append(tw_listen(&touch.pointee.events.down, { ctx, data in
            guard let ctx, let data else { return }
            let s = Unmanaged<Seat>.fromOpaque(ctx).takeUnretainedValue()
            let e = data.assumingMemoryBound(to: wlr_touch_down_event.self)
            let (x, y) = s.layoutPoint(e.pointee.x, e.pointee.y)
            guard case .surface(let surface, let sx, let sy, let owner)? = s.target(at: x, y) else { return }
            if case .window(let t) = owner { s.focus(t) }
            s.touchOrigins[e.pointee.touch_id] = (x - sx, y - sy)
            _ = wlr_seat_touch_notify_down(s.seat, surface, e.pointee.time_msec, e.pointee.touch_id, sx, sy)
        }, me))
        group.append(tw_listen(&touch.pointee.events.motion, { ctx, data in
            guard let ctx, let data else { return }
            let s = Unmanaged<Seat>.fromOpaque(ctx).takeUnretainedValue()
            let e = data.assumingMemoryBound(to: wlr_touch_motion_event.self)
            guard let o = s.touchOrigins[e.pointee.touch_id] else { return }
            let (x, y) = s.layoutPoint(e.pointee.x, e.pointee.y)
            wlr_seat_touch_notify_motion(s.seat, e.pointee.time_msec, e.pointee.touch_id, x - o.x, y - o.y)
        }, me))
        group.append(tw_listen(&touch.pointee.events.up, { ctx, data in
            guard let ctx, let data else { return }
            let s = Unmanaged<Seat>.fromOpaque(ctx).takeUnretainedValue()
            let e = data.assumingMemoryBound(to: wlr_touch_up_event.self)
            guard s.touchOrigins.removeValue(forKey: e.pointee.touch_id) != nil else { return }
            _ = wlr_seat_touch_notify_up(s.seat, e.pointee.time_msec, e.pointee.touch_id)
        }, me))
        group.append(tw_listen(&touch.pointee.events.cancel, { ctx, data in
            guard let ctx, let data else { return }
            let s = Unmanaged<Seat>.fromOpaque(ctx).takeUnretainedValue()
            let e = data.assumingMemoryBound(to: wlr_touch_cancel_event.self)
            guard s.touchOrigins.removeValue(forKey: e.pointee.touch_id) != nil else { return }
            wlr_seat_touch_notify_clear_focus(s.seat, e.pointee.time_msec, e.pointee.touch_id)
        }, me))
        group.append(tw_listen(&touch.pointee.events.frame, { ctx, _ in
            guard let ctx else { return }
            wlr_seat_touch_notify_frame(Unmanaged<Seat>.fromOpaque(ctx).takeUnretainedValue().seat)
        }, me))
        group.append(tw_listen(&touch.pointee.base.events.destroy, { ctx, data in
            guard let ctx, let data else { return }
            guard let t = wlr_touch_from_input_device(data.assumingMemoryBound(to: wlr_input_device.self)) else { return }
            Unmanaged<Seat>.fromOpaque(ctx).takeUnretainedValue().forget(device: UnsafeMutableRawPointer(t))
        }, me))
        deviceListeners[UnsafeMutableRawPointer(touch)] = group
        addCapability(UInt32(WL_SEAT_CAPABILITY_TOUCH.rawValue))
    }

    private func layoutPoint(_ fx: Double, _ fy: Double) -> (Double, Double) {
        let b = compositor.layout.bounds
        return (Double(b.x) + fx * Double(b.width), Double(b.y) + fy * Double(b.height))
    }

    private func addCapability(_ cap: UInt32) {
        capabilities |= cap
        wlr_seat_set_capabilities(seat, capabilities)
    }

    // MARK: - Stand-in devices (tests; what libinput hands a compositor)

    /// A pointer the WindowServer owns. Move it with `tw_stand_in_pointer_move`
    /// (0…1 of the layout) and press with `tw_stand_in_pointer_button`.
    package func addStandInPointer() -> UnsafeMutablePointer<wlr_pointer>? {
        guard let p = tw_stand_in_pointer_create() else { return nil }
        standInPointers.append(p)
        attach(pointer: p)
        return p
    }

    /// A keyboard with no keymap of its own, as libinput's arrive: it gets
    /// the session's.
    package func addStandInKeyboard() -> UnsafeMutablePointer<wlr_keyboard>? {
        guard let k = tw_stand_in_keyboard_create() else { return nil }
        standInKeyboards.append(k)
        giveKeymap(to: k)
        attach(keyboard: k)
        return k
    }

    // MARK: - Keymap

    /// A keyboard that arrived without a keymap (libinput's never have one)
    /// gets one, or keys reach clients as codes nobody can read (ADE §2.70).
    private func giveKeymap(to keyboard: UnsafeMutablePointer<wlr_keyboard>) {
        guard keyboard.pointee.keymap == nil, let keymap = Self.compileKeymap(defaults: keyboardDefaults) else { return }
        defer { xkb_keymap_unref(keymap) }
        _ = wlr_keyboard_set_keymap(keyboard, keymap)
        wlr_keyboard_set_repeat_info(keyboard, 25, 600)
    }

    /// The session's layout: `XKB_DEFAULT_*` in the environment wins
    /// (xkbcommon reads it); else `XKBLayout`, `XKBVariant` and `XKBOptions`
    /// in the WindowServer's preferences domain; else xkbcommon's default.
    package static func compileKeymap(defaults: UserDefaults?) -> OpaquePointer? {
        guard let ctx = xkb_context_new(XKB_CONTEXT_NO_FLAGS) else { return nil }
        defer { xkb_context_unref(ctx) }
        if getenv("XKB_DEFAULT_LAYOUT") == nil, let layout = defaults?.string(forKey: "XKBLayout"), !layout.isEmpty {
            let variant = defaults?.string(forKey: "XKBVariant") ?? "", options = defaults?.string(forKey: "XKBOptions") ?? ""
            let km = layout.withCString { l in
                variant.withCString { v in
                    options.withCString { o in
                        var names = xkb_rule_names(rules: nil, model: nil, layout: l,
                                                   variant: variant.isEmpty ? nil : v,
                                                   options: options.isEmpty ? nil : o)
                        return xkb_keymap_new_from_names(ctx, &names, XKB_KEYMAP_COMPILE_NO_FLAGS)
                    }
                }
            }
            if let km { return km }
            ServerLog.say("keyboard: layout \(layout) does not compile; using the default")
        }
        return xkb_keymap_new_from_names(ctx, nil, XKB_KEYMAP_COMPILE_NO_FLAGS)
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
        let code = e.pointee.keycode
        guard e.pointee.state == WL_KEYBOARD_KEY_STATE_PRESSED else { return consumedKeys.remove(code) != nil }
        guard let state = keyboard.pointee.xkb_state else { return false }
        var syms: UnsafePointer<xkb_keysym_t>?
        let n = xkb_state_key_get_syms(state, code + 8, &syms)
        guard n > 0, let syms else { return false }
        let mods = wlr_keyboard_get_modifiers(keyboard)
        for i in 0..<Int(n) {
            let sym = syms[i]
            // Ctrl-Alt-F1…F12 (xkb's XF86Switch_VT_n): a text console. Only
            // with a session to switch; otherwise the key goes on.
            if sym >= Self.symVT1 && sym < Self.symVT1 + 12, compositor.session.changeVT(sym - Self.symVT1 + 1) {
                return consume(code)
            }
            // ⌥⌘-Esc: Force Quit.
            if sym == Self.symEscape, mods & Self.modAlt != 0, mods & Self.modLogo != 0 {
                let app = focused?.client
                if let onForceQuit { onForceQuit(app) } else { ServerLog.say("Force Quit asked for; no shell to ask yet") }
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

    private func consume(_ code: UInt32) -> Bool {
        consumedKeys.insert(code)
        keybindsFired += 1
        return true
    }

    // MARK: - Hit-testing

    package enum Owner { case window(Toplevel), popup(PopupSurface), layer(LayerSurface), lock }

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
            guard let (s, sx, sy) = compositor.lock?.surface(at: x, y) else { return nil }
            return .surface(s, sx, sy, .lock)
        }
        for p in compositor.visiblePopupsFrontToBack {
            guard let o = p.origin else { continue }
            if let leaf = Self.leaf(of: p.surface, x - Double(o.x), y - Double(o.y)) {
                return .surface(leaf.surface, leaf.x, leaf.y, .popup(p))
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
                    if let leaf = Self.leaf(of: t.surface, x - Double(t.surfaceX), y - Double(t.surfaceY)) {
                        return .surface(leaf.surface, leaf.x, leaf.y, .window(t))
                    }
                    return .frame(t, .content, fx, fy)
                case .growBox where t.maximized:
                    if let leaf = Self.leaf(of: t.surface, x - Double(t.surfaceX), y - Double(t.surfaceY)) {
                        return .surface(leaf.surface, leaf.x, leaf.y, .window(t))
                    }
                default:
                    return .frame(t, region, fx, fy)
                }
                // Beyond the title bar but inside the surface (a client's
                // own shadow or popover margin): the surface decides.
            }
            if let leaf = Self.leaf(of: t.surface, x - Double(t.surfaceX), y - Double(t.surfaceY)) {
                return .surface(leaf.surface, leaf.x, leaf.y, .window(t))
            }
        }
        return layerTarget(at: x, y, in: [.bottom, .background])
    }

    private func layerTarget(at x: Double, _ y: Double, in bands: [SceneBand]) -> PointerTarget? {
        for l in compositor.visibleLayers(in: bands) {
            if let leaf = Self.leaf(of: l.surface, x - Double(l.rect.x), y - Double(l.rect.y)) {
                return .surface(leaf.surface, leaf.x, leaf.y, .layer(l))
            }
        }
        return nil
    }

    /// The surface in `root`'s tree under a root-local point, in its own
    /// coordinates; wlroots honours each surface's input region.
    static func leaf(of root: UnsafeMutablePointer<wlr_surface>, _ lx: Double, _ ly: Double)
        -> (surface: UnsafeMutablePointer<wlr_surface>, x: Double, y: Double)? {
        var sx = 0.0, sy = 0.0
        guard let s = wlr_surface_surface_at(root, lx, ly, &sx, &sy) else { return nil }
        return (s, sx, sy)
    }

    // MARK: - Pointer

    /// A relative device's motion: the delta goes to whoever has the
    /// pointer (relative-pointer), then a constraint decides where the
    /// pointer itself goes.
    private func relativeMotion(_ e: UnsafeMutablePointer<wlr_pointer_motion_event>) {
        let ev = e.pointee
        compositor.constraints?.sendRelative(dx: ev.delta_x, dy: ev.delta_y, unaccelDX: ev.unaccel_dx,
                                             unaccelDY: ev.unaccel_dy, timeMsec: ev.time_msec)
        let toX = cursorX + ev.delta_x, toY = cursorY + ev.delta_y
        if compositor.moving == nil, compositor.resizing == nil, let c = compositor.constraints {
            guard let (x, y) = c.constrain(fromX: cursorX, fromY: cursorY, toX: toX, toY: toY) else {
                compositor.idle?.activity(seat: seat)
                wlr_seat_pointer_notify_frame(seat)
                return
            }
            moveCursor(to: x, y, timeMsec: ev.time_msec)
        } else {
            moveCursor(to: toX, toY, timeMsec: ev.time_msec)
        }
    }

    private func moveCursor(to x: Double, _ y: Double, timeMsec: UInt32) {
        (cursorX, cursorY) = compositor.layout.clamp(x, y)
        compositor.stage.noteInput(at: Mono.now())
        compositor.idle?.activity(seat: seat)
        defer { compositor.constraints?.refresh() }
        updateCursorNode()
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
                compositor.stage.expectReply(from: s, kind: .pointer, inputAt: now)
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
        guard let held, seat.pointee.pointer_state.button_count > 0, seat.pointee.drag == nil,
              !compositor.locked else { return false }
        let state = seat.pointee.pointer_state
        if state.grab == state.default_grab, state.focused_surface == held.surface {
            wlr_seat_pointer_notify_motion(seat, timeMsec, cursorX - held.x, cursorY - held.y)
        } else if case .surface(let s, let sx, let sy, _)? = hit, wl_resource_get_client(s.pointee.resource) == held.client {
            wlr_seat_pointer_enter(seat, s, sx, sy)
            wlr_seat_pointer_notify_motion(seat, timeMsec, sx, sy)
        } else {
            wlr_seat_pointer_clear_focus(seat)
        }
        return true
    }

    /// Give the pointer to what is under it.
    private func point(at hit: PointerTarget?, timeMsec: UInt32) {
        switch hit {
        case .surface(let s, let sx, let sy, _)?:
            // `notify_enter` sends enter only when the surface changes: this
            // is the whole of enter and leave, between subsurfaces too.
            wlr_seat_pointer_notify_enter(seat, s, sx, sy)
            wlr_seat_pointer_notify_motion(seat, timeMsec, sx, sy)
        case .frame(_, let region, _, _)?:
            // No client owns a frame: whoever had the pointer is told it left.
            wlr_seat_pointer_clear_focus(seat)
            setCursor(.shape(region == .growBox ? .nwseResize : .default))
        case nil:
            wlr_seat_pointer_clear_focus(seat)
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
        guard seat.pointee.pointer_state.button_count == 0 else { return }
        held = nil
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
        compositor.idle?.activity(seat: seat)
        let pressed = state == WL_POINTER_BUTTON_STATE_PRESSED
        if pressed { unansweredInputAt = Mono.now() }
        if !pressed, compositor.moving != nil || compositor.resizing != nil {
            compositor.endMove()
            compositor.endResize()
            _ = wlr_seat_pointer_notify_button(seat, timeMsec, button, state)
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
        if held != nil, seat.pointee.pointer_state.button_count > 0 {
            _ = wlr_seat_pointer_notify_button(seat, timeMsec, button, state)
            endHold(timeMsec: timeMsec)
            return
        }
        switch hit {
        case .frame(let t, let region, _, _)?:
            guard pressed else { return }
            // With a menu open, a press outside it only dismisses it. No
            // client owns a frame, so the popup's grab never hears this one.
            if seat.pointee.pointer_state.grab != seat.pointee.pointer_state.default_grab, seat.pointee.drag == nil {
                wlr_seat_pointer_end_grab(seat)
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
            let dismissing = seat.pointee.pointer_state.grab != seat.pointee.pointer_state.default_grab
                && seat.pointee.pointer_state.focused_surface == nil
            // Focus first, so the client gets the press already active.
            if pressed, !dismissing {
                switch owner {
                case .window(let t): focus(t)
                case .layer(let l) where l.takesKeyboardOnClick: giveKeyboard(to: l)
                default: break
                }
            }
            _ = wlr_seat_pointer_notify_button(seat, timeMsec, button, state)
            if pressed, seat.pointee.pointer_state.button_count == 1,
               seat.pointee.pointer_state.focused_surface == surface {
                held = (wl_resource_get_client(surface.pointee.resource), surface, cursorX - sx, cursorY - sy)
            }
        case nil:
            _ = wlr_seat_pointer_notify_button(seat, timeMsec, button, state)
        }
    }

    private func perform(_ b: FrameArt.Button, on t: Toplevel) {
        switch b {
        case .close: wlr_xdg_toplevel_send_close(t.xdg)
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
        compositor.raise(t)
        deskBeforeMenu = nil
        guard focused !== t else {
            // The active window clicked while an on-demand layer (the menu
            // bar) had the keyboard: the keyboard comes back to it.
            if keyboardLayer != nil, windowsTakeKeyboard { keyboardLayer = nil; enterKeyboard(t.surface) }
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
            _ = wlr_xdg_toplevel_set_activated(old.xdg, false)
            compositor.refreshArt(old)
        }
        _ = wlr_xdg_toplevel_set_activated(t.xdg, true)
        compositor.refreshArt(t)
        if windowsTakeKeyboard { keyboardLayer = nil; enterKeyboard(t.surface) }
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
        guard let l = keyboardLayer, l.layer == 0, wl_resource_get_client(l.surface.pointee.resource) == client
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
        enterKeyboard(l.surface)
    }

    /// A layer surface opened a menu (a popup with a grab): it has the
    /// keyboard while any is open, whether or not it takes it on a click.
    /// `wlr_seat_keyboard_enter` goes past the popup's keyboard grab, which
    /// ignores the ordinary call.
    func menuOpened(on l: LayerSurface) {
        guard !compositor.locked, !(keyboardLayer?.wantsExclusiveKeyboard ?? false) else { return }
        remember(before: l)
        keyboardLayer = l
        enterKeyboardPastGrabs(l.surface)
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
              keyboardLayer === l || seat.pointee.keyboard_state.focused_surface == l.surface else { return }
        keyboardLayer = nil
        if let desk = deskBeforeMenu, desk.mapped {
            deskBeforeMenu = nil
            keyboardLayer = desk
            enterKeyboardPastGrabs(desk.surface)
        } else if let t = focused {
            enterKeyboardPastGrabs(t.surface)
        } else {
            wlr_seat_keyboard_clear_focus(seat)
        }
    }

    private func enterKeyboardPastGrabs(_ s: UnsafeMutablePointer<wlr_surface>) {
        guard let kbd = wlr_seat_get_keyboard(seat) else { return }
        wlr_seat_keyboard_enter(seat, s, &kbd.pointee.keycodes.0, kbd.pointee.num_keycodes, &kbd.pointee.modifiers)
    }

    /// A layer surface went: the keyboard goes back to the active window.
    func layerGone(_ l: LayerSurface) {
        // A bar gone with its menu open gives nothing back.
        if keyboardLayer === l || deskBeforeMenu === l { deskBeforeMenu = nil }
        guard keyboardLayer === l else { return }
        keyboardLayer = nil
        if compositor.locked { return }
        if let t = focused { enterKeyboard(t.surface) } else { wlr_seat_keyboard_notify_clear_focus(seat) }
    }

    /// Locked: nobody behind the lock keeps the pointer or the keys.
    func sessionLocked() {
        endSwitching(cancelled: true)
        pressedLight = nil
        hoveredFrame = nil
        held = nil
        wlr_seat_pointer_clear_focus(seat)
        wlr_seat_keyboard_notify_clear_focus(seat)
        if let s = compositor.lock?.firstMapped { enterKeyboard(s) }
    }

    /// A lock surface drew: it gets the keyboard if no lock surface has it.
    func lockSurfaceCommitted(_ s: UnsafeMutablePointer<wlr_surface>) {
        guard compositor.locked else { return }
        let has = seat.pointee.keyboard_state.focused_surface
        if has == nil || has.map({ f in !(compositor.lock?.surfaces.contains { $0.surface == f } ?? false) }) == true {
            enterKeyboard(s)
        }
        if seat.pointee.pointer_state.focused_surface == nil, let (ls, sx, sy) = compositor.lock?.surface(at: cursorX, cursorY) {
            wlr_seat_pointer_notify_enter(seat, ls, sx, sy)
        }
    }

    /// Unlocked: the keyboard goes back where it was.
    func sessionUnlocked() {
        wlr_seat_pointer_clear_focus(seat)
        if let l = keyboardLayer { enterKeyboard(l.surface) } else if let t = focused { enterKeyboard(t.surface) } else {
            wlr_seat_keyboard_notify_clear_focus(seat)
        }
    }

    private func enterKeyboard(_ s: UnsafeMutablePointer<wlr_surface>) {
        guard let kbd = wlr_seat_get_keyboard(seat) else { return }
        wlr_seat_keyboard_notify_enter(seat, s, &kbd.pointee.keycodes.0, kbd.pointee.num_keycodes, &kbd.pointee.modifiers)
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
                _ = wlr_xdg_toplevel_set_activated(old.xdg, false)
                compositor.refreshArt(old)
            }
            if keyboardLayer == nil, !compositor.locked { wlr_seat_keyboard_notify_clear_focus(seat) }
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
            _ = wlr_xdg_toplevel_set_activated(t.xdg, false)
            compositor.refreshArt(t)
        }
        focused = nil
        compositor.windowlessFront = app
        if keyboardLayer == nil, !compositor.locked { wlr_seat_keyboard_notify_clear_focus(seat) }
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
        if surface != cursorSurface {
            dropCursorSurface()
            cursorSurface = surface
            let me = Unmanaged.passUnretained(self).toOpaque()
            cursorSurfaceListeners.append(tw_listen(&surface.pointee.events.destroy, { ctx, _ in
                guard let ctx else { return }
                Unmanaged<Seat>.fromOpaque(ctx).takeUnretainedValue().setCursor(.shape(.default))
            }, me))
            // An attach offset moves the hotspot the other way.
            cursorSurfaceListeners.append(tw_listen(&surface.pointee.events.commit, { ctx, _ in
                guard let ctx else { return }
                let s = Unmanaged<Seat>.fromOpaque(ctx).takeUnretainedValue()
                guard let cs = s.cursorSurface else { return }
                s.cursorHotX -= cs.pointee.current.dx
                s.cursorHotY -= cs.pointee.current.dy
                s.updateCursorNode()
            }, me))
        }
        cursorHotX = hotX; cursorHotY = hotY
        cursorImage = .client
        updateCursorNode(rebuild: true)
    }

    private func dropCursorSurface() {
        for l in cursorSurfaceListeners { tw_listener_free(l) }
        cursorSurfaceListeners = []
        cursorSurface = nil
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
                if let s = cursorSurface { cursorNode = stage.add(.surface(s), band: .cursor, x: 0, y: 0) }
            case .shape(let shape):
                if let p = compositor.art.pointer(shape, scale: compositor.scale) {
                    cursorNode = stage.add(.texture(p.texture), band: .cursor, x: 0, y: 0, width: p.size, height: p.size)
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

    private func startDragIcon(_ icon: UnsafeMutablePointer<wlr_drag_icon>?) {
        guard let icon, let s = icon.pointee.surface else { return }
        let cx = Int32(cursorX.rounded(.down)), cy = Int32(cursorY.rounded(.down))
        dragIconNode = compositor.stage.add(.surface(s), band: .cursor, x: cx, y: cy)
        dragIconListener = tw_listen(&icon.pointee.events.destroy, { ctx, _ in
            guard let ctx else { return }
            let seat = Unmanaged<Seat>.fromOpaque(ctx).takeUnretainedValue()
            if let n = seat.dragIconNode { seat.compositor.stage.remove(n) }
            seat.dragIconNode = nil
            tw_listener_free(seat.dragIconListener)
            seat.dragIconListener = nil
        }, Unmanaged.passUnretained(self).toOpaque())
    }
}
