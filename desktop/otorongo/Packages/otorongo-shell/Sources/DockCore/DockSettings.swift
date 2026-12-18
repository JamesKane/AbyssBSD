// SPDX-License-Identifier: BSD-2-Clause
//
// What the person chose in Dock preferences (PHASE6 S2: the pane saves them under Jaguar's
// `com.apple.dock` names in the domain `org.otorongo.dock`) and what the Dock does with it.
//
// The Dock reads them from its defaults at start. When the pane changes one it saves, then posts
// `DockSettings.changedNotification` through `notifyd` with the whole choice as one line of text
// (`tilesize=64;magnification=1;…`) as the object, so a running Dock takes it without reading the
// file again. Anything unreadable is the default for its key, and sizes are clamped.

import Foundation
@_spi(Otorongo) import CoreGraphics

/// Which edge of the display the Dock stands on, and the mapping between the shelf's own space
/// (along it from its left, and up from its edge) and the view's (x right, y up).
package enum DockPosition: String, Sendable, CaseIterable {
    case bottom, left, right

    package var isVertical: Bool { self != .bottom }

    /// The size of the surface in view space, from its size in shelf space (`along` × `across`).
    package func viewSize(along: CGFloat, across: CGFloat) -> CGSize {
        isVertical ? CGSize(width: across, height: along) : CGSize(width: along, height: across)
    }

    /// A rectangle in the shelf's space, on a surface `along` long, in the view's space.
    ///
    /// Along runs from the top down at a side, as a Mac's does: the Finder is at the top.
    package func viewRect(_ r: CGRect, along: CGFloat, across: CGFloat) -> CGRect {
        switch self {
        case .bottom: return r
        case .left: return CGRect(x: r.minY, y: along - r.maxX, width: r.height, height: r.width)
        case .right: return CGRect(x: across - r.maxY, y: along - r.maxX, width: r.height, height: r.width)
        }
    }

    /// A point of the view as the shelf's space has it: along, then up from the edge.
    package func shelfPoint(_ p: CGPoint, along: CGFloat, across: CGFloat) -> CGPoint {
        switch self {
        case .bottom: return p
        case .left: return CGPoint(x: along - p.y, y: p.x)
        case .right: return CGPoint(x: along - p.y, y: across - p.x)
        }
    }

    /// The transform that takes the shelf's space to the view's, for drawing the shelf itself.
    package func transform(along: CGFloat, across: CGFloat) -> CGAffineTransform {
        switch self {
        case .bottom: return .identity
        case .left: return CGAffineTransform(a: 0, b: -1, c: 1, d: 0, tx: 0, ty: along)
        case .right: return CGAffineTransform(a: 0, b: -1, c: -1, d: 0, tx: across, ty: along)
        }
    }

    /// Which way "up" from the shelf goes in the view, as a unit step.
    package var rise: CGVector {
        switch self {
        case .bottom: return CGVector(dx: 0, dy: 1)
        case .left: return CGVector(dx: 1, dy: 0)
        case .right: return CGVector(dx: -1, dy: 0)
        }
    }

    /// The edges of the display the Dock holds to.
    package var edgeBit: UInt32 { self == .bottom ? 2 : self == .left ? 4 : 8 }
}

package struct DockSettings: Equatable, Sendable {
    package enum MinimizeEffect: String, Sendable { case genie, scale }

    package static let sizeRange = 16...128
    package static let changedNotification = Notification.Name("org.otorongo.dock.prefchanged")

    package var tileSize = 64
    package var magnification = false
    package var largeSize = 128
    package var position = DockPosition.bottom
    /// Nil when the person never chose: the WindowServer's own setting (the environment) holds.
    package var minimizeEffect: MinimizeEffect?
    package var animatesLaunch = true
    package var autohides = false

    package init() {}

    static func clamp(_ v: Int) -> Int { min(max(v, sizeRange.lowerBound), sizeRange.upperBound) }

    /// The side a magnified tile grows to, nil with magnification off or no room to grow.
    package var largest: CGFloat? {
        guard magnification, largeSize > tileSize else { return nil }
        return CGFloat(largeSize)
    }

    /// From the defaults: `get` answers for a key with what is stored.
    package init(_ get: (String) -> Any?) {
        func int(_ k: String) -> Int? { (get(k) as? NSNumber)?.intValue ?? (get(k) as? String).flatMap(Int.init) }
        func bool(_ k: String) -> Bool? {
            if let n = get(k) as? NSNumber { return n.boolValue }
            switch get(k) as? String { case "1", "true", "YES": return true; case "0", "false", "NO": return false; default: return nil }
        }
        if let v = int("tilesize") { tileSize = Self.clamp(v) }
        magnification = bool("magnification") ?? magnification
        if let v = int("largesize") { largeSize = Self.clamp(v) }
        position = (get("orientation") as? String).flatMap(DockPosition.init(rawValue:)) ?? .bottom
        minimizeEffect = (get("mineffect") as? String).flatMap(MinimizeEffect.init(rawValue:))
        animatesLaunch = bool("launchanim") ?? animatesLaunch
        autohides = bool("autohide") ?? autohides
    }

    /// The choice as the pane posts it: `key=value` pairs, `;` between.
    package init(encoded: String) {
        var values: [String: String] = [:]
        for pair in encoded.split(separator: ";") {
            let parts = pair.split(separator: "=", maxSplits: 1)
            if parts.count == 2 { values[String(parts[0])] = String(parts[1]) }
        }
        self.init { values[$0] }
    }

    package var encoded: String {
        var out = "tilesize=\(tileSize);magnification=\(magnification ? 1 : 0);largesize=\(largeSize)"
        out += ";orientation=\(position.rawValue);launchanim=\(animatesLaunch ? 1 : 0);autohide=\(autohides ? 1 : 0)"
        if let minimizeEffect { out += ";mineffect=\(minimizeEffect.rawValue)" }
        return out
    }
}
