// SPDX-License-Identifier: BSD-2-Clause
//
// Hot corners (PHASE7 S7). Screen Effects' Hot Corners tab stores, for each corner of the screen, whether the
// screen effect starts when the pointer is there (1), is kept from starting there (2) or nothing (0). The pointer
// is tracked here, so the compositor acts on it: when the pointer has rested in a corner for the dwell time, the
// corner's action runs once; it runs again only after the pointer has left the corner and come back.
//
// - The effects themselves are not built, so "start the screen effect" is what the idle time starts: the screen
//   lock, and only when the pane asks for a password (an unguarded lock has nothing to guard). loginwindow starts
//   the lock when its control socket is asked to `lock`, as for the system menu's Lock Screen.
// - 3 is Exposé (all windows), for a corner set by hand; the pane does not offer it yet. F10 and F11 do not exist,
//   so there is no application or desktop variant to choose.
// - The settings are read when the pointer arrives in a corner, as bytes from the pane's property list, which is
//   a few hundred bytes: nothing watches the file and nothing is read while the pointer is elsewhere.
// - Time is an absolute monotonic count in nanoseconds that the compositor reads through `hotCornerClock`, so the
//   tests move it by hand. The dwell itself is waited out by one event-loop timer that is armed on arrival
//   and disarmed on leaving; with the pointer still the timer is the only cost.

import CWlroots
import Foundation
@_spi(Otorongo) import OtoIPC
@_spi(Otorongo) import OtoPlatform

#if canImport(Glibc)
import Glibc
#endif

/// The corners, in the order the pane stores them.
package enum HotCorner: Int, CaseIterable, Sendable {
    case topLeft, topRight, bottomLeft, bottomRight
}

package enum HotCornerAction: Equatable, Sendable {
    case none
    /// The screen effect: the screen lock for now.
    case screenEffect
    case expose
}

package struct HotCornerSettings: Equatable, Sendable {
    package var corners: [HotCornerAction]
    package var asksForPassword: Bool
    /// The corners the pane set to "never start the effect here": the pointer in one holds back the idle lock.
    package var neverCorners: [Bool]
    package init(corners: [HotCornerAction] = Array(repeating: .none, count: 4), asksForPassword: Bool = false,
                 neverCorners: [Bool] = Array(repeating: false, count: 4)) {
        self.corners = corners; self.asksForPassword = asksForPassword; self.neverCorners = neverCorners
    }

    /// The domain Screen Effects writes (`ScreenEffectsKeys`).
    static let cornerKeys = ["cornerTopLeft", "cornerTopRight", "cornerBottomLeft", "cornerBottomRight"]

    package static func path(home: String, environment: [String: String]) -> String {
        var dir = home + "/.config"
        if let x = environment["XDG_CONFIG_HOME"], x.utf8.first == UInt8(ascii: "/") { dir = x }
        return dir + "/org.otorongo.screensaver.plist"
    }

    /// What the property list `data` asks for; no corner acts when it is missing or not the expected shape.
    package init(plist data: Data?) {
        self.init()
        guard let data, data.count <= 1 << 20,
              let root = unsafe try? PropertyListSerialization.propertyList(from: data, format: nil) as? [String: Any]
        else { return }
        asksForPassword = (root["askForPassword"] as? Int) == 1
        corners = Self.cornerKeys.map { key in
            switch root[key] as? Int {
            case 1: .screenEffect
            case 3: .expose
            default: .none
            }
        }
        neverCorners = Self.cornerKeys.map { (root[$0] as? Int) == 2 }
    }

    package static func fromFile() -> HotCornerSettings {
        let env = ProcessInfo.processInfo.environment
        let home = env["HOME"] ?? NSHomeDirectory()
        return HotCornerSettings(plist: FileManager.default.contents(atPath: path(home: home, environment: env)))
    }

    /// Whether the pointer resting in `corner` keeps the idle lock from starting.
    package func holdsBackIdle(_ corner: HotCorner) -> Bool { neverCorners[corner.rawValue] }

    /// What the corner does, with the password question taken into account.
    package func action(for corner: HotCorner) -> HotCornerAction {
        let a = corners[corner.rawValue]
        return a == .screenEffect && !asksForPassword ? .none : a
    }
}

/// Which corner the pointer rests in and for how long. No clock and no timers: callers pass `now`.
package struct HotCornerTracker: Equatable, Sendable {
    /// How long the pointer rests before the corner acts: 0.3 s.
    package static let dwell: UInt64 = 300_000_000
    /// How near both edges counts as the corner, in pixels.
    package static let reach = 2.0

    package private(set) var corner: HotCorner?
    private var since: UInt64 = 0
    private var done = false
    package init() {}

    /// The corner of `bounds` (the whole layout) that (x, y) is in, if any.
    package static func corner(atX x: Double, y: Double, in bounds: Rect) -> HotCorner? {
        let left = x < Double(bounds.x) + reach, right = x >= Double(bounds.x + bounds.width) - reach
        let top = y < Double(bounds.y) + reach, bottom = y >= Double(bounds.y + bounds.height) - reach
        switch (left, right, top, bottom) {
        case (true, _, true, _): return .topLeft
        case (_, true, true, _): return .topRight
        case (true, _, _, true): return .bottomLeft
        case (_, true, _, true): return .bottomRight
        default: return nil
        }
    }

    /// The pointer is now in `corner` (nil: in none). True when it has just arrived in one, which is when the
    /// dwell timer is to be armed.
    @discardableResult
    package mutating func moved(to corner: HotCorner?, now: UInt64) -> Bool {
        guard corner != self.corner else { return false }
        self.corner = corner; since = now; done = false
        return corner != nil
    }

    /// The corner whose dwell has passed, once per arrival.
    package mutating func due(now: UInt64) -> HotCorner? {
        guard let corner, !done, Mono.since(since, now) >= Self.dwell else { return nil }
        done = true
        return corner
    }

    /// Nanoseconds until the dwell passes, for the timer; nil when nothing waits.
    package func remaining(now: UInt64) -> UInt64? {
        guard corner != nil, !done else { return nil }
        return Self.dwell - min(Mono.since(since, now), Self.dwell)
    }
}

extension Compositor {
    /// The pointer moved to (x, y). Called for every motion, before anything else sees it.
    func hotCornerPointerMoved(_ x: Double, _ y: Double) {
        var corner: HotCorner?
        if expose == nil, moving == nil, resizing == nil, !locked, !layout.displays.isEmpty {
            corner = HotCornerTracker.corner(atX: x, y: y, in: layout.bounds)
        }
        if corner == nil && hotCorners.corner == nil { return }
        let now = hotCornerClock()
        if hotCorners.moved(to: corner, now: now) {
            hotCornerSettingsRead = hotCornerSettings()
            idle?.heldByCorner = corner.map { hotCornerSettingsRead.holdsBackIdle($0) } ?? false
            armHotCornerTimer(now: now)
        } else if corner == nil {
            idle?.heldByCorner = false
            disarmHotCornerTimer()
        }
    }

    /// The dwell timer fired, or a test says the time has come: run the corner's action if the pointer still rests.
    package func hotCornerDwellElapsed() {
        guard let c = hotCorners.due(now: hotCornerClock()) else { return }
        let action = hotCornerSettingsRead.action(for: c)
        ServerLog.trace("hotcorner \(c) \(action)")
        hotCornerFires.append((c, action))
        switch action {
        case .none: break
        case .screenEffect: hotCornerLock()
        case .expose: toggleExpose()
        }
    }

    private func armHotCornerTimer(now: UInt64) {
        // Nothing to wait for in a corner that does nothing.
        guard hotCorners.corner.map({ hotCornerSettingsRead.action(for: $0) != .none }) == true,
              let left = hotCorners.remaining(now: now) else { return }
        if unsafe hotCornerTimer == nil {
            unsafe hotCornerTimer = unsafe wl_event_loop_add_timer(wl_display_get_event_loop(session.display), { data in
                guard let data = unsafe data else { return 0 }
                unsafe Unmanaged<Compositor>.fromOpaque(data).takeUnretainedValue().hotCornerDwellElapsed()
                return 0
            }, unsafe Unmanaged.passUnretained(self).toOpaque())
        }
        if let t = unsafe hotCornerTimer { _ = unsafe wl_event_source_timer_update(t, Int32(max(1, (left + 999_999) / 1_000_000))) }
    }

    private func disarmHotCornerTimer() {
        if let t = unsafe hotCornerTimer { _ = unsafe wl_event_source_timer_update(t, 0) }
    }

    func removeHotCornerTimer() {
        if let t = unsafe hotCornerTimer { _ = unsafe wl_event_source_remove(t) }
        unsafe hotCornerTimer = nil
    }

    /// Ask loginwindow, over its control socket, to lock the screen; on another thread, never waiting.
    package static func askLoginWindowToLock() {
        let path = IPC.runtimeDirPath() + "/loginwindow.sock"
        DispatchQueue.global().async {
            do {
                // `release()` and an explicit close: an OwnedFD is closed after its last use, which for `.raw` as the last argument is before the call.
                let sock = try IPC.connect(path: path).release()
                defer { close(sock) }
                Bootstrap.applyTimeouts(sock, seconds: 2)
                var request = Msg()
                request.set("method", "lock")
                try IPC.send(request, on: sock)
                var reply = try IPC.receive(on: sock)
                reply.closeFDs()
                if reply.bool("ok") != true { ServerLog.say("hot corner lock: loginwindow said no") }
            } catch {
                ServerLog.say("hot corner lock: \(error)")
            }
        }
    }
}
