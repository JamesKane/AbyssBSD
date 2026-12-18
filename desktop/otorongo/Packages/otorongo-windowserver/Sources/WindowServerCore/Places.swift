// SPDX-License-Identifier: BSD-2-Clause
//
// Remembered window places: a window reopens where it was left, by app and
// title, as Jaguar's windows do (WINDOWSERVER-AND-SHELL §5). ADE kept them in
// a PoolConfig file (undertow WindowPlaces.swift, e329b0c2^/381a0bc4,
// relicensed BSD-2-Clause by the owner); here they live in the
// WindowServer's preferences domain, as everything else Otorongo remembers.

import Foundation

/// Where a window's frame was, in layout points.
package struct WindowPlace: Equatable, Sendable {
    package var x, y: Int32
    package init(x: Int32, y: Int32) { self.x = x; self.y = y }
}

/// Somewhere places are kept.
package protocol PlaceStore: AnyObject {
    func place(forKey key: String) -> WindowPlace?
    func remember(_ place: WindowPlace, forKey key: String)
}

package enum WindowPlaces {
    /// The key a window's place is kept under: its app and its title. A
    /// window with neither has no identity to remember it by.
    package static func key(appID: String?, title: String?) -> String? {
        let a = appID ?? "", t = title ?? ""
        if a.isEmpty && t.isEmpty { return nil }
        return a + "\u{1F}" + t
    }
}

/// Places in memory: tests, and a session with no preferences.
package final class MemoryPlaces: PlaceStore {
    private var places: [String: WindowPlace] = [:]
    package init() {}
    package func place(forKey key: String) -> WindowPlace? { places[key] }
    package func remember(_ place: WindowPlace, forKey key: String) { places[key] = place }
}

/// Places in a preferences domain (`org.otorongo.WindowServer` by default),
/// under one dictionary key, `WindowPlaces`: `[key: [x, y]]`.
package final class DefaultsPlaces: PlaceStore {
    private let defaults: UserDefaults
    private static let key = "WindowPlaces"
    /// At most this many windows are remembered; the oldest are forgotten.
    private static let limit = 256
    private var order: [String] = []

    package init?(domain: String = "org.otorongo.WindowServer") {
        guard let d = UserDefaults(suiteName: domain) else { return nil }
        defaults = d
        order = Array(all().keys)
    }

    private func all() -> [String: [Int]] {
        (defaults.dictionary(forKey: Self.key) as? [String: [Int]]) ?? [:]
    }

    package func place(forKey key: String) -> WindowPlace? {
        guard let v = all()[key], v.count == 2 else { return nil }
        return WindowPlace(x: Int32(clamping: v[0]), y: Int32(clamping: v[1]))
    }

    package func remember(_ place: WindowPlace, forKey key: String) {
        var d = all()
        d[key] = [Int(place.x), Int(place.y)]
        order.removeAll { $0 == key }
        order.append(key)
        while order.count > Self.limit { d[order.removeFirst()] = nil }
        defaults.set(d, forKey: Self.key)
    }
}
