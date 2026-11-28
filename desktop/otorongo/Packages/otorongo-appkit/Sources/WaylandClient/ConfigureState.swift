// SPDX-License-Identifier: BSD-2-Clause
//
// The xdg-shell configure sequence as a pure state machine. From the logic
// in ADE's `surface/Window.swift` (381a0bc4), relicensed BSD-2-Clause by the
// owner, pulled out so it is tested without a compositor.
//
// A configure is one atomic answer: `xdg_toplevel.configure` carries the
// size and the states, `configure_bounds` the room there is, and
// `xdg_surface.configure` says "that is all of it". Applying half of it
// leaves a window that was maximized and doesn't know it (ADE P9.4).

/// What the compositor says a toplevel is.
public struct ToplevelStates: OptionSet, Sendable, Hashable {
    public let rawValue: UInt32
    public init(rawValue: UInt32) { self.rawValue = rawValue }
    public static let maximized  = ToplevelStates(rawValue: 1 << 0)
    public static let fullscreen = ToplevelStates(rawValue: 1 << 1)
    public static let resizing   = ToplevelStates(rawValue: 1 << 2)
    public static let activated  = ToplevelStates(rawValue: 1 << 3)
    public static let suspended  = ToplevelStates(rawValue: 1 << 4)

    /// From `xdg_toplevel.state` values (1 maximized … 9 suspended).
    public init(xdgStates: [UInt32]) {
        var s: ToplevelStates = []
        for v in xdgStates {
            switch v {
            case 1: s.insert(.maximized)
            case 2: s.insert(.fullscreen)
            case 3: s.insert(.resizing)
            case 4: s.insert(.activated)
            case 9: s.insert(.suspended)
            default: break      // tiled edges and constrained: not used
            }
        }
        self = s
    }
}

public struct ConfigureState: Sendable, Equatable {
    /// The size in effect, in logical (surface) points.
    public private(set) var width: Int32
    public private(set) var height: Int32
    public private(set) var states: ToplevelStates = []
    /// The most room the compositor will give (`configure_bounds`), if known.
    public private(set) var bounds: (width: Int32, height: Int32)?
    /// Set once the first configure has been acknowledged.
    public private(set) var configured = false

    private var pendingWidth: Int32
    private var pendingHeight: Int32
    private var pendingStates: ToplevelStates = []

    public init(width: Int32, height: Int32) {
        self.width = width; self.height = height
        pendingWidth = width; pendingHeight = height
    }

    public static func == (a: ConfigureState, b: ConfigureState) -> Bool {
        a.width == b.width && a.height == b.height && a.states == b.states && a.configured == b.configured
            && a.bounds?.width == b.bounds?.width && a.bounds?.height == b.bounds?.height
    }

    /// `xdg_toplevel.configure`: 0 for a dimension leaves it to the client.
    public mutating func toplevel(width: Int32, height: Int32, states: ToplevelStates) {
        if width > 0 { pendingWidth = width }
        if height > 0 { pendingHeight = height }
        pendingStates = states
    }

    /// `xdg_toplevel.configure_bounds` (0 × 0: no limit known).
    public mutating func bounds(width: Int32, height: Int32) {
        bounds = width > 0 && height > 0 ? (width, height) : nil
    }

    /// The client asks for a size of its own (before or between configures).
    public mutating func request(width: Int32, height: Int32) {
        pendingWidth = width; pendingHeight = height
    }

    /// What one `xdg_surface.configure` changed.
    public struct Change: Sendable, Equatable {
        public var size = false
        public var states = false
        public var suspension = false
        public var first = false
    }

    /// `xdg_surface.configure`: apply everything staged.
    public mutating func apply() -> Change {
        var c = Change()
        c.first = !configured
        let next = pendingStates
        // A size the compositor left to us stays within its bounds, unless
        // the window is maximized or fullscreen, where the size is its own.
        var w = pendingWidth, h = pendingHeight
        if let b = bounds, next.isDisjoint(with: [.maximized, .fullscreen]) {
            w = min(w, b.width); h = min(h, b.height)
        }
        c.size = w != width || h != height || !configured
        c.states = next.subtracting(.suspended) != states.subtracting(.suspended)
        c.suspension = next.contains(.suspended) != states.contains(.suspended)
        width = max(1, w); height = max(1, h)
        pendingWidth = width; pendingHeight = height
        states = next
        configured = true
        return c
    }
}

/// A surface's scale: fractional (`wp_fractional_scale_v1`, in 120ths) when
/// the compositor offers it, else the integer `preferred_buffer_scale`
/// (wl_surface v6), else the largest scale of the outputs it is on.
public struct SurfaceScale: Sendable, Equatable {
    /// The scale ×120, as `wp_fractional_scale_v1.preferred_scale` says it.
    public private(set) var scale120: Int32 = 120
    public let fractional: Bool

    public init(fractional: Bool) { self.fractional = fractional }

    public var scale: Double { Double(scale120) / 120 }
    /// The integer buffer scale to set when not fractional.
    public var bufferScale: Int32 { fractional ? 1 : max(1, scale120 / 120) }

    /// Fractional: `preferred_scale`. Returns whether it changed.
    @discardableResult
    public mutating func preferred120(_ s: Int32) -> Bool {
        let v = max(1, s)
        defer { scale120 = v }
        return v != scale120
    }

    /// Integer: `preferred_buffer_scale`, or the outputs' maximum.
    @discardableResult
    public mutating func integer(_ s: Int32) -> Bool {
        guard !fractional else { return false }
        return preferred120(max(1, s) * 120)
    }

    /// The buffer's pixel size for a logical size: rounded half up, as the
    /// fractional-scale protocol asks.
    public func pixels(_ logical: Int32) -> Int32 {
        max(1, Int32((Int64(logical) * Int64(scale120) + 60) / 120))
    }
}
