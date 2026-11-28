// SPDX-License-Identifier: BSD-2-Clause
//
// The stage: what the compositor puts on screen, once, mirrored into every
// output's scene. A window may span two displays, and each output's scene
// culls what it cannot show, so a node is added to all of them. Every call
// here is off the present path (a map, a move, a raise); the scenes' latch
// is where frames are made.

import CWlroots

/// One node on the stage: the same node in each output's scene.
package final class StageNode {
    fileprivate var parts: [(scene: SurfaceScene, node: SceneNode)] = []
    package fileprivate(set) var content: SceneContent
    package fileprivate(set) var band: SceneBand
    package fileprivate(set) var x: Int32, y: Int32, width: Int32, height: Int32
    package fileprivate(set) var visible = true
    package fileprivate(set) var alpha: Float = 1

    fileprivate init(_ content: SceneContent, band: SceneBand, x: Int32, y: Int32, width: Int32, height: Int32) {
        self.content = content; self.band = band
        self.x = x; self.y = y; self.width = width; self.height = height
    }
}

package final class Stage {
    package private(set) var scenes: [SurfaceScene] = []
    /// Every live node, bottom to top within each band (for a scene that
    /// arrives later and has to be told everything).
    private var nodes: [StageNode] = []

    package init() {}

    /// A new output's scene: it gets every node there already is, in order.
    /// Each surface's acquire point under explicit sync, for every scene
    /// adopted now or later (nil without it).
    package var acquire: ((UnsafeMutablePointer<wlr_surface>) -> (UnsafeMutablePointer<wlr_drm_syncobj_timeline>?, UInt64))? {
        didSet { for s in scenes { s.acquire = acquire } }
    }

    package func adopt(_ scene: SurfaceScene) {
        scene.acquire = acquire
        scenes.append(scene)
        for band in SceneBand.allCases {
            for n in nodes where n.band == band { mirror(n, into: scene) }
        }
    }

    package func drop(_ scene: SurfaceScene) {
        scenes.removeAll { $0 === scene }
        for n in nodes { n.parts.removeAll { $0.scene === scene } }
    }

    private func mirror(_ n: StageNode, into scene: SurfaceScene) {
        guard let node = scene.add(n.content, band: n.band, x: n.x, y: n.y, width: n.width, height: n.height,
                                   alpha: n.alpha) else {
            ServerLog.say("scene \(scene.displayName) is full; a node is missing from it")
            return
        }
        if !n.visible { scene.setVisible(node, false) }
        n.parts.append((scene, node))
    }

    /// A node at the top of `band`.
    package func add(_ content: SceneContent, band: SceneBand, x: Int32, y: Int32,
                     width: Int32 = 0, height: Int32 = 0) -> StageNode {
        let n = StageNode(content, band: band, x: x, y: y, width: width, height: height)
        for s in scenes { mirror(n, into: s) }
        nodes.append(n)
        return n
    }

    package func remove(_ n: StageNode) {
        for p in n.parts { p.scene.remove(p.node) }
        n.parts = []
        nodes.removeAll { $0 === n }
    }

    package func move(_ n: StageNode, x: Int32, y: Int32) {
        guard n.x != x || n.y != y else { return }
        n.x = x; n.y = y
        for p in n.parts { p.scene.move(p.node, x: x, y: y) }
    }

    package func resize(_ n: StageNode, width: Int32, height: Int32) {
        guard n.width != width || n.height != height else { return }
        n.width = width; n.height = height
        for p in n.parts { p.scene.resize(p.node, width: width, height: height) }
    }

    package func frame(_ n: StageNode, x: Int32, y: Int32, width: Int32, height: Int32) {
        move(n, x: x, y: y)
        resize(n, width: width, height: height)
    }

    package func set(_ n: StageNode, _ content: SceneContent) {
        n.content = content
        for p in n.parts { p.scene.set(p.node, content) }
    }

    package func setVisible(_ n: StageNode, _ on: Bool) {
        guard n.visible != on else { return }
        n.visible = on
        for p in n.parts { p.scene.setVisible(p.node, on) }
    }

    package func setAlpha(_ n: StageNode, _ a: Float) {
        n.alpha = a
        for p in n.parts { p.scene.setAlpha(p.node, a) }
    }

    /// To the top of its band.
    package func raise(_ n: StageNode) {
        for p in n.parts { p.scene.raise(p.node) }
        if let i = nodes.firstIndex(where: { $0 === n }) { nodes.remove(at: i); nodes.append(n) }
    }

    /// To the bottom of its band.
    package func lower(_ n: StageNode) {
        for p in n.parts { p.scene.lower(p.node) }
        if let i = nodes.firstIndex(where: { $0 === n }) { nodes.remove(at: i); nodes.insert(n, at: 0) }
    }

    /// Ask every scene to draw its next frame (the theme or the pointer
    /// changed in a way the nodes don't show).
    package func invalidate() { for s in scenes { s.invalidate() } }

    /// Note an input event on every scene: the next frame carries it (C6).
    package func noteInput(at time: UInt64) { for s in scenes { s.noteInput(at: time) } }

    /// The node order in the first scene's `band` (for tests).
    package func order(in band: SceneBand) -> [StageNode] {
        guard let s = scenes.first else { return [] }
        let slots = s.paintOrder
        return slots.compactMap { slot in nodes.first { n in n.band == band && n.parts.contains { $0.scene === s && $0.node == slot } } }
    }
}
