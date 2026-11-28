// SPDX-License-Identifier: BSD-2-Clause
//
// Art is drawn once and kept: a frame is redrawn only when its window's
// size, title, active state, button state or scale changes, and a shadow
// once per (active, scale). `renders` counts the draws, so a test can see
// that the cache works rather than assume it (ADE kept the same witness).

/// The art for one thing (one window's frame), redrawn when its key changes.
@_spi(Otorongo)
public final class ArtSlot<Key: Equatable, Value> {
    private var key: Key?
    private var value: Value?
    /// How many times the slot drew.
    public private(set) var renders = 0

    public init() {}

    /// The value for `key`, drawn by `make` only if the key changed.
    public func get(_ key: Key, _ make: (Key) throws -> Value) rethrows -> Value {
        if let value, self.key == key { return value }
        let v = try make(key)
        self.key = key; value = v; renders += 1
        return v
    }

    /// Forget the art (the theme changed).
    public func reset() { key = nil; value = nil }
}

/// Art shared by many things (shadows by (active, scale)), drawn once per key.
@_spi(Otorongo)
public final class ArtCache<Key: Hashable, Value> {
    private var values: [Key: Value] = [:]
    /// How many times the cache drew.
    public private(set) var renders = 0

    public init() {}

    public func get(_ key: Key, _ make: (Key) throws -> Value) rethrows -> Value {
        if let v = values[key] { return v }
        let v = try make(key)
        values[key] = v; renders += 1
        return v
    }

    public func removeAll() { values.removeAll() }
}
