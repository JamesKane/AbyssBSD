// SPDX-License-Identifier: BSD-2-Clause
//
// Window: an xdg-shell toplevel drawn into double-buffered wl_shm buffers.
// From ADE's `surface/Window.swift` (381a0bc4), relicensed BSD-2-Clause by
// the owner.
//
// The toolkit attaches as a `WindowDelegate`: it is handed a premultiplied
// BGRA (little-endian ARGB8888) buffer to draw and receives input in logical
// surface coordinates (top-left origin). Drawing is paced by frame callbacks
// (§2.11): a redraw asked for while a frame is in flight waits for `done`.
//
// Added for Otorongo:
// - **Client-side frames.** The window asks `xdg_decoration` for
//   client-side mode (AppKit draws the Aqua frame) and sets its window
//   geometry to the whole surface, so the WindowServer draws only the
//   shadow (FRAMEWORKS §2.7).
// - **Scale:** fractional (`wp_fractional_scale_v1` + `wp_viewporter`)
//   when offered, else `preferred_buffer_scale` (wl_surface v6), else the
//   outputs' maximum.
// - The configure sequence is `ConfigureState`, a tested value.

import Foundation
import CWaylandProtocols

/// A CPU-mapped drawing target: premultiplied BGRA (ARGB8888 little-endian,
/// CoreGraphics' `premultipliedFirst | byteOrder32Little`). `width` and
/// `height` are in pixels; `scale` is pixels per logical point.
@safe // plain dimensions plus a raw pixel pointer valid only inside the render call; `data` is unsafe-typed, so every touch of the pixels is still marked `unsafe`
public struct PixelBuffer {
    public let data: UnsafeMutableRawPointer
    public let width: Int32
    public let height: Int32
    public let stride: Int32
    public let scale: Double

    public init(data: UnsafeMutableRawPointer, width: Int32, height: Int32, stride: Int32, scale: Double) {
        unsafe self.data = unsafe data; self.width = width; self.height = height; self.stride = stride; self.scale = scale
    }
}

/// What a toolkit window does with its Wayland window. Every method is in
/// the protocol body so a conformer's version is the one that runs (§2.11).
public protocol WindowDelegate: AnyObject {
    /// Draw the whole window into `buffer`.
    func render(_ window: Window, into buffer: PixelBuffer)
    func pointerEntered(_ window: Window, x: Double, y: Double)
    func pointerLeft(_ window: Window)
    func pointerMoved(_ window: Window, x: Double, y: Double)
    /// `button` is the evdev code (0x110 left, 0x111 right, 0x112 middle);
    /// `time` the compositor's millisecond timestamp.
    func pointerButton(_ window: Window, button: UInt32, pressed: Bool, time: UInt32)
    /// `axis` 0 vertical, 1 horizontal; `value` in logical points.
    func pointerAxis(_ window: Window, axis: UInt32, value: Double)
    func keyEvent(_ window: Window, _ event: KeyEvent)
    func keyboardFocusChanged(_ window: Window, focused: Bool)
    /// The modifier keys held changed. It comes after the key event of a
    /// modifier, whose own `modifiers` say what was held before it.
    func keyboardModifiersChanged(_ window: Window, _ modifiers: KeyModifiers)
    /// A frame was shown: advance an animation here (call `setNeedsDisplay`).
    func windowDidRenderFrame(_ window: Window)
    /// The compositor asked the window to close (the close light of a
    /// server frame, a Dock menu, Log Out).
    func windowShouldClose(_ window: Window)
    /// A configure changed the size or the states (activated, maximized…).
    func windowDidConfigure(_ window: Window, change: ConfigureState.Change)
    func windowScaleChanged(_ window: Window)
}

public extension WindowDelegate {
    func pointerEntered(_ window: Window, x: Double, y: Double) {}
    func pointerLeft(_ window: Window) {}
    func pointerMoved(_ window: Window, x: Double, y: Double) {}
    func pointerButton(_ window: Window, button: UInt32, pressed: Bool, time: UInt32) {}
    func pointerAxis(_ window: Window, axis: UInt32, value: Double) {}
    func keyEvent(_ window: Window, _ event: KeyEvent) {}
    func keyboardFocusChanged(_ window: Window, focused: Bool) {}
    func keyboardModifiersChanged(_ window: Window, _ modifiers: KeyModifiers) {}
    func windowDidRenderFrame(_ window: Window) {}
    func windowShouldClose(_ window: Window) {}
    func windowDidConfigure(_ window: Window, change: ConfigureState.Change) {}
    func windowScaleChanged(_ window: Window) {}
}

/// A wl_shm buffer and its mapping.
@safe // owns its mapping and wl_buffer, released in deinit; `data` is unsafe-typed
final class ShmBuffer {
    let wlBuffer: OpaquePointer
    let data: UnsafeMutableRawPointer
    let length: Int
    let width, height, stride: Int32
    var busy = false
    /// The surface drawing into it: a release lets a redraw that found both
    /// buffers busy go ahead (ADE waited for a frame callback that, with no
    /// frame in flight, never came).
    weak var owner: Surface?

    init?(display: Display, width: Int32, height: Int32) {
        guard let shm = unsafe display.shm, width > 0, height > 0 else { return nil }
        let stride = width * 4
        let length = Int(stride) * Int(height)
        let fd = wc_create_shm(length)
        guard fd >= 0 else { return nil }
        defer { close(fd) }                 // the compositor keeps its own mapping
        guard let map = unsafe mmap(nil, length, PROT_READ | PROT_WRITE, MAP_SHARED, fd, 0),
              unsafe map != UnsafeMutableRawPointer(bitPattern: -1) else { return nil }
        guard let pool = unsafe wl_shm_create_pool(shm, fd, Int32(length)) else { unsafe munmap(map, length); return nil }
        defer { unsafe wl_shm_pool_destroy(pool) }
        guard let buf = unsafe wl_shm_pool_create_buffer(pool, 0, width, height, stride, WL_SHM_FORMAT_ARGB8888.rawValue)
        else { unsafe munmap(map, length); return nil }
        unsafe wlBuffer = unsafe buf; unsafe data = unsafe map; self.length = length
        self.width = width; self.height = height; self.stride = stride
        let l = unsafe display.listeners.shared("wl_buffer") { () -> wl_buffer_listener in
            var bl = wl_buffer_listener()
            unsafe bl.release = { data, _ in
                guard let data = unsafe data else { return }
                let b = unsafe Unmanaged<ShmBuffer>.fromOpaque(data).takeUnretainedValue()
                b.busy = false
                if let o = b.owner, o.needsRedraw, !o.framePending, !o.tornDown { o.renderAndCommit() }
            }
            return bl
        }
        unsafe wcAttach(buf, l, Unmanaged.passUnretained(self).toOpaque())
    }

    func destroy() {
        unsafe wl_buffer_destroy(wlBuffer)
        unsafe munmap(data, length)
    }
}

/// Which edge or corner an interactive resize drags: `xdg_toplevel`'s values.
public struct ResizeEdge: OptionSet, Sendable {
    public let rawValue: UInt32
    public init(rawValue: UInt32) { self.rawValue = rawValue }
    public static let top    = ResizeEdge(rawValue: 1)
    public static let bottom = ResizeEdge(rawValue: 2)
    public static let left   = ResizeEdge(rawValue: 4)
    public static let right  = ResizeEdge(rawValue: 8)
    public static let bottomRight: ResizeEdge = [.bottom, .right]
}

/// A surface that can hold the keyboard: a window, or a layer surface that
/// asked for it.
protocol KeyboardOwner: AnyObject {
    func keyEvent(_ event: KeyEvent)
    func keyboardFocusChanged(_ focused: Bool)
    func keyboardModifiersChanged(_ modifiers: KeyModifiers)
}

/// How a surface keeps its scale and its frame callbacks: shared by windows
/// and popups.
@safe // wraps Wayland client objects it creates and destroys itself; pointer members are unsafe-typed, so each dereference is marked `unsafe`
public class Surface: SurfaceOwner {
    let display: Display
    let surface: OpaquePointer
    private(set) var scaling: SurfaceScale
    private var fractional: OpaquePointer?
    private var viewport: OpaquePointer?
    private var enteredOutputs: [OpaquePointer] = unsafe []
    private var preferredInteger: Int32?

    var buffers: [ShmBuffer] = []
    var needsRedraw = true
    var framePending = false
    var frameCallback: OpaquePointer?
    var tornDown = false
    /// The serial of the last time the keyboard came here; nil if never. The
    /// WindowServer numbers its events in one sequence for all its clients,
    /// so two connections' surfaces can be put in order by it.
    public internal(set) var keyboardEnterSerial: UInt32?
    var logicalWidth: Int32
    var logicalHeight: Int32
    /// How many times this surface has drawn (tests).
    private(set) var framesDrawn = 0

    init?(display: Display, width: Int32, height: Int32) {
        guard let compositor = unsafe display.compositor, let s = unsafe wl_compositor_create_surface(compositor) else { return nil }
        self.display = display
        unsafe surface = unsafe s
        logicalWidth = max(1, width); logicalHeight = max(1, height)
        scaling = SurfaceScale(fractional: display.fractionalScaling)
        let me = unsafe Unmanaged.passUnretained(self).toOpaque()
        unsafe wcAttach(s, display.listeners.shared("wl_surface", Self.surfaceListener), unsafe me)
        if display.fractionalScaling, let m = unsafe display.fractionalScaleManager, let v = unsafe display.viewporter {
            unsafe fractional = unsafe wp_fractional_scale_manager_v1_get_fractional_scale(m, s)
            unsafe viewport = unsafe wp_viewporter_get_viewport(v, s)
            if let f = unsafe fractional {
                let l = unsafe display.listeners.shared("wp_fractional_scale_v1") { () -> wp_fractional_scale_v1_listener in
                    var fl = wp_fractional_scale_v1_listener()
                    unsafe fl.preferred_scale = { data, _, s120 in
                        guard let data = unsafe data else { return }
                        let me = unsafe Unmanaged<Surface>.fromOpaque(data).takeUnretainedValue()
                        if me.scaling.preferred120(Int32(bitPattern: s120)) { me.scaleChanged() }
                    }
                    return fl
                }
                unsafe wcAttach(f, l, me)
            }
        }
    }

    private static func surfaceListener() -> wl_surface_listener {
        var sl = wl_surface_listener()
        unsafe sl.enter = { data, _, output in
            guard let data = unsafe data, let output = unsafe output else { return }
            let me = unsafe Unmanaged<Surface>.fromOpaque(data).takeUnretainedValue()
            if unsafe !me.enteredOutputs.contains(output) { unsafe me.enteredOutputs.append(output) }
            me.outputsChanged()
        }
        unsafe sl.leave = { data, _, output in
            guard let data = unsafe data, let output = unsafe output else { return }
            let me = unsafe Unmanaged<Surface>.fromOpaque(data).takeUnretainedValue()
            unsafe me.enteredOutputs.removeAll { $0 == output }
            me.outputsChanged()
        }
        // wl_surface v6: the compositor's own answer, preferred over guessing
        // from the outputs.
        unsafe sl.preferred_buffer_scale = { data, _, factor in
            guard let data = unsafe data else { return }
            let me = unsafe Unmanaged<Surface>.fromOpaque(data).takeUnretainedValue()
            me.preferredInteger = factor
            if me.scaling.integer(factor) { me.scaleChanged() }
        }
        unsafe sl.preferred_buffer_transform = { _, _, _ in }
        return sl
    }

    /// Outputs or their scales changed: re-evaluate an integer scale.
    func outputsChanged() {
        guard !scaling.fractional, preferredInteger == nil else { return }
        var s: Int32 = 1
        for unsafe o in unsafe enteredOutputs { s = unsafe max(s, display.scale(ofOutput: o)) }
        if scaling.integer(s) { scaleChanged() }
    }

    func scaleChanged() {
        guard !tornDown else { return }
        if !buffers.isEmpty { allocateBuffers() }
        scaleDidChange()
        setNeedsDisplay()
    }

    /// For subclasses: tell the delegate.
    func scaleDidChange() {}

    /// Start from a parent's scale (a popup), until the compositor says
    /// otherwise for this surface.
    func adoptScale(_ s: SurfaceScale) {
        if s.fractional == scaling.fractional { scaling = s }
    }

    public var scale: Double { scaling.scale }

    func allocateBuffers() {
        for b in buffers { b.destroy() }
        buffers.removeAll()
        let w = scaling.pixels(logicalWidth), h = scaling.pixels(logicalHeight)
        for _ in 0..<2 {
            if let b = ShmBuffer(display: display, width: w, height: h) { b.owner = self; buffers.append(b) }
        }
    }

    public func setNeedsDisplay() {
        guard !tornDown else { return }
        needsRedraw = true
        if !framePending { renderAndCommit() }
    }

    /// Whether drawing is held (a suspended window draws nothing).
    var holdsDrawing: Bool { false }

    func draw(into buffer: PixelBuffer) {}
    func beforeCommit() {}
    func frameShown() {}

    func renderAndCommit() {
        guard !tornDown, !buffers.isEmpty else { return }
        if holdsDrawing {
            needsRedraw = true
            unsafe wl_surface_commit(surface)
            display.requestsQueued()
            return
        }
        guard let buf = buffers.first(where: { !$0.busy }) else { needsRedraw = true; return }
        unsafe draw(into: PixelBuffer(data: buf.data, width: buf.width, height: buf.height, stride: buf.stride,
                               scale: scaling.scale))
        framesDrawn += 1
        buf.busy = true
        unsafe wl_surface_attach(surface, buf.wlBuffer, 0, 0)
        if let viewport = unsafe viewport {
            unsafe wl_surface_set_buffer_scale(surface, 1)
            unsafe wp_viewport_set_destination(viewport, logicalWidth, logicalHeight)
        } else {
            unsafe wl_surface_set_buffer_scale(surface, scaling.bufferScale)
        }
        unsafe wl_surface_damage_buffer(surface, 0, 0, buf.width, buf.height)
        if let cb = unsafe wl_surface_frame(surface) {
            unsafe frameCallback = unsafe cb
            // One listener for every frame callback (ADE allocated one per frame).
            let l = unsafe display.listeners.shared("wl_callback.frame") { () -> wl_callback_listener in
                var cl = wl_callback_listener()
                unsafe cl.done = { data, cb, _ in
                    if let cb = unsafe cb { unsafe wl_callback_destroy(cb) }
                    guard let data = unsafe data else { return }
                    let me = unsafe Unmanaged<Surface>.fromOpaque(data).takeUnretainedValue()
                    unsafe me.frameCallback = nil
                    me.framePending = false
                    guard !me.tornDown else { return }
                    me.frameShown()
                    if me.needsRedraw { me.renderAndCommit() }
                }
                return cl
            }
            unsafe wcAttach(cb, l, Unmanaged.passUnretained(self).toOpaque())
            framePending = true
        }
        needsRedraw = false
        beforeCommit()
        unsafe wl_surface_commit(surface)
        display.requestsQueued()
    }

    /// Tear the surface's own objects down: the pending frame callback first
    /// (its data is this object, unretained; ADE P15.6), then the rest.
    func teardownSurface() {
        if let c = unsafe frameCallback { unsafe wl_callback_destroy(c); unsafe frameCallback = nil }
        for b in buffers { b.destroy() }
        buffers.removeAll()
        if let f = unsafe fractional { unsafe wp_fractional_scale_v1_destroy(f); unsafe fractional = nil }
        if let v = unsafe viewport { unsafe wp_viewport_destroy(v); unsafe viewport = nil }
    }

    // Input: overridden by Window and Popup.
    func pointerEntered(x: Double, y: Double) {}
    func pointerLeft() {}
    func pointerMoved(x: Double, y: Double) {}
    func pointerButton(_ button: UInt32, pressed: Bool, time: UInt32) {}
    func pointerAxis(_ axis: UInt32, value: Double) {}
}

