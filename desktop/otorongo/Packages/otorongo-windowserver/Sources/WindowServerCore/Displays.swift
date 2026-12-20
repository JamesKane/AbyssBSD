// SPDX-License-Identifier: BSD-2-Clause
//
// Where each output sits in the desktop, as pure values. From ADE
// (e329b0c2^/381a0bc4, undertow Displays.swift and LayerShell.swift's Rect),
// relicensed BSD-2-Clause by the owner.
//
// The desktop is one coordinate space, the **layout**, and each output shows
// a rectangle of it. Windows, layer surfaces, popups and the pointer live in
// layout coordinates; only the scene that draws an output subtracts its
// origin. The first display is the **main display**, as on a Mac: the menu
// bar and the Dock go there, new windows open there, and it sits at the
// origin. Configuration storage moves to a preferences domain with output
// management (P2.7); ADE's displays.ini lines are not imported.

/// A rectangle in layout coordinates.
package struct Rect: Equatable, Sendable {
    package var x, y, width, height: Int32
    package init(x: Int32, y: Int32, width: Int32, height: Int32) {
        self.x = x; self.y = y; self.width = width; self.height = height
    }
}

package struct DisplayBox: Equatable, Sendable {
    /// The output's name (`HEADLESS-1`, `DP-2`), the key everything uses.
    package var name: String
    /// Where it sits in the layout, and its size in layout units (its mode
    /// divided by its scale).
    package var x, y, width, height: Int32
    /// Buffer pixels per layout unit.
    package var scale: Double

    package init(name: String, x: Int32, y: Int32, width: Int32, height: Int32, scale: Double = 1) {
        self.name = name; self.x = x; self.y = y; self.width = width; self.height = height; self.scale = scale
    }

    package var rect: Rect { Rect(x: x, y: y, width: width, height: height) }

    package func contains(_ px: Double, _ py: Double) -> Bool {
        px >= Double(x) && py >= Double(y) && px < Double(x + width) && py < Double(y + height)
    }
}

package struct DisplayLayout: Equatable, Sendable {
    /// In order; the first is the main display.
    package private(set) var displays: [DisplayBox]

    package init(_ displays: [DisplayBox]) { self.displays = displays }

    /// Outputs side by side, left to right, tops aligned: where a newly found
    /// output goes when nothing says otherwise.
    package static func row(_ sizes: [(name: String, width: Int32, height: Int32)]) -> DisplayLayout {
        var x: Int32 = 0
        return DisplayLayout(sizes.map { s in
            defer { x += s.width }
            return DisplayBox(name: s.name, x: x, y: 0, width: s.width, height: s.height)
        })
    }

    package var main: DisplayBox? { displays.first }
    package var isEmpty: Bool { displays.isEmpty }

    package func named(_ name: String) -> DisplayBox? { displays.first { $0.name == name } }

    /// The smallest rectangle holding every display.
    package var bounds: Rect {
        guard let f = displays.first else { return Rect(x: 0, y: 0, width: 0, height: 0) }
        var x0 = f.x, y0 = f.y, x1 = f.x + f.width, y1 = f.y + f.height
        for d in displays.dropFirst() {
            x0 = min(x0, d.x); y0 = min(y0, d.y)
            x1 = max(x1, d.x + d.width); y1 = max(y1, d.y + d.height)
        }
        return Rect(x: x0, y: y0, width: x1 - x0, height: y1 - y0)
    }

    /// The display a point is on, if any: there may be gaps between them.
    package func display(at px: Double, _ py: Double) -> DisplayBox? {
        displays.first { $0.contains(px, py) }
    }

    /// The display a rectangle is mostly on: the one holding its centre, else
    /// the one it overlaps most, else the main display.
    package func display(for r: Rect) -> DisplayBox? {
        let cx = Double(r.x) + Double(r.width) / 2, cy = Double(r.y) + Double(r.height) / 2
        if let d = display(at: cx, cy) { return d }
        func overlap(_ d: DisplayBox) -> Int64 {
            let w = min(r.x + r.width, d.x + d.width) - max(r.x, d.x)
            let h = min(r.y + r.height, d.y + d.height) - max(r.y, d.y)
            return w > 0 && h > 0 ? Int64(w) * Int64(h) : 0
        }
        if let best = displays.max(by: { overlap($0) < overlap($1) }), overlap(best) > 0 { return best }
        return main
    }

    /// Keep a point on some display: the nearest point of the nearest one. A
    /// pointer in a gap between screens addresses nothing anyone can see.
    package func clamp(_ px: Double, _ py: Double) -> (Double, Double) {
        if display(at: px, py) != nil { return (px, py) }
        var best = (px, py), bestD = Double.infinity
        for d in displays {
            let cx = min(max(px, Double(d.x)), Double(d.x + d.width) - 1)
            let cy = min(max(py, Double(d.y)), Double(d.y + d.height) - 1)
            let dist = (cx - px) * (cx - px) + (cy - py) * (cy - py)
            if dist < bestD { bestD = dist; best = (cx, cy) }
        }
        return best
    }

    /// Replace one display's box (a mode, a move, a scale), keeping the order.
    package mutating func update(_ box: DisplayBox) {
        if let i = displays.firstIndex(where: { $0.name == box.name }) { displays[i] = box }
    }

    package mutating func add(_ box: DisplayBox) { displays.append(box) }

    package mutating func remove(_ name: String) { displays.removeAll { $0.name == name } }

    /// Put a display back at `index` (clamped): the main display is the
    /// first, so a main display that returns goes to the front.
    package mutating func insert(_ box: DisplayBox, at index: Int) {
        displays.insert(box, at: min(max(index, 0), displays.count))
    }

    /// Where `name` is in the order, if present.
    package func index(of name: String) -> Int? { displays.firstIndex { $0.name == name } }

    /// The same display under another name (its connector was renumbered).
    package mutating func rename(_ old: String, to new: String) {
        if let i = index(of: old) { displays[i].name = new }
    }

    /// The layout as one line for the log: `HEADLESS-1 1024x768@0,0 main;
    /// HEADLESS-2 800x600@1024,0`.
    package var summary: String {
        displays.enumerated().map { i, d in
            "\(d.name) \(d.width)x\(d.height)@\(d.x),\(d.y)" + (d.scale != 1 ? " scale \(d.scale)" : "")
                + (i == 0 ? " main" : "")
        }.joined(separator: "; ")
    }
}

/// One output as a configuration names it: its mode in buffer pixels, where
/// it sits, and its scale. Its layout box is the mode divided by the scale.
package struct DisplaySetting: Equatable, Sendable {
    package var name: String
    package var enabled: Bool
    package var modeWidth, modeHeight: Int32
    /// mHz; 0 for "whatever the output has".
    package var refreshMilliHz: Int32
    package var x, y: Int32
    package var scale: Double

    package init(name: String, enabled: Bool = true, modeWidth: Int32, modeHeight: Int32,
                 refreshMilliHz: Int32 = 0, x: Int32, y: Int32, scale: Double = 1) {
        self.name = name; self.enabled = enabled; self.modeWidth = modeWidth; self.modeHeight = modeHeight
        self.refreshMilliHz = refreshMilliHz; self.x = x; self.y = y; self.scale = scale
    }

    package var box: DisplayBox {
        DisplayBox(name: name, x: x, y: y,
                   width: Int32((Double(modeWidth) / scale).rounded()),
                   height: Int32((Double(modeHeight) / scale).rounded()), scale: scale)
    }
}

package enum DisplaysConfig {
    /// Why a requested arrangement is refused, in words; empty when it may be
    /// applied. A configuration is applied whole or not at all.
    package static func problems(_ settings: [DisplaySetting]) -> [String] {
        if settings.isEmpty { return ["a configuration must name at least one display"] }
        var out: [String] = []
        for s in settings where !s.enabled {
            out.append("\(s.name): turning a display off is not supported yet")
        }
        for s in settings {
            if !(0.5...4).contains(s.scale) { out.append("\(s.name): a scale of \(s.scale) is outside 0.5 to 4") }
            if s.modeWidth <= 0 || s.modeHeight <= 0 { out.append("\(s.name): \(s.modeWidth)x\(s.modeHeight) is not a mode") }
        }
        let boxes = settings.filter(\.enabled).map(\.box)
        for (i, a) in boxes.enumerated() {
            for b in boxes[(i + 1)...] {
                let w = min(a.x + a.width, b.x + b.width) - max(a.x, b.x)
                let h = min(a.y + a.height, b.y + b.height) - max(a.y, b.y)
                if w > 0 && h > 0 { out.append("\(a.name) and \(b.name) overlap") }
            }
        }
        return out
    }
}
