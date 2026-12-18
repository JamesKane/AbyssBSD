// SPDX-License-Identifier: BSD-2-Clause
//
// The stage: what the compositor puts on screen, once, mirrored into every
// output's scene. A window may span two displays, and each output's scene
// culls what it cannot show, so a node is added to all of them. Every call
// here is off the present path (a map, a move, a raise); the scenes' latch
// is where frames are made.

import CWlroots

/// One node on the stage: the same node in each output's scene.
@safe // its `content` is an @unsafe borrowed pointer, flagged at every use; the node itself owns nothing it can free twice
package final class StageNode {
    fileprivate var parts: [(scene: SurfaceScene, node: SceneNode)] = []
    package fileprivate(set) var content: SceneContent
    package fileprivate(set) var band: SceneBand
    package fileprivate(set) var x: Int32, y: Int32, width: Int32, height: Int32
    package fileprivate(set) var visible = true
    package fileprivate(set) var alpha: Float = 1
    package fileprivate(set) var warp = Warp.none

    fileprivate init(_ content: SceneContent, band: SceneBand, x: Int32, y: Int32, width: Int32, height: Int32) {
        self.content = content; self.band = band
        self.x = x; self.y = y; self.width = width; self.height = height
    }
}

@safe // holds compositor-owned pointers only while its destroy listener keeps it registered, and frees its own listeners in deinit; pointer members stay unsafe-typed, so each dereference is marked `unsafe`
package final class Stage {
    package private(set) var scenes: [SurfaceScene] = []
    /// Every live node, bottom to top within each band (for a scene that
    /// arrives later and has to be told everything).
    private var nodes: [StageNode] = []

    package init() {}

    /// The one wait for a surface's reply, shared by every scene.
    package let replyWatch = ReplyWatch()
    /// On the watched surface: its commits, and its end. A destroyed
    /// surface must disarm the watch, since a new one can be given the same
    /// address.
    private var replyCommit: UnsafeMutablePointer<tw_listener>?
    private var replyDestroy: UnsafeMutablePointer<tw_listener>?

    deinit { stopListeningForReply() }

    /// The next new content `surface` commits, once a display draws it,
    /// answers the input at `inputAt` (C6). Off the present path.
    package func expectReply(from surface: UnsafeMutablePointer<wlr_surface>, kind: ReplyKind = .menu,
                             inputAt: UInt64) {
        stopListeningForReply()
        let me = unsafe Unmanaged.passUnretained(self).toOpaque()
        unsafe replyCommit = unsafe tw_listen(&surface.pointee.events.commit, { ctx, data in
            guard let ctx = unsafe ctx, let data = unsafe data else { return }
            let committed = unsafe data.assumingMemoryBound(to: wlr_surface.self).pointee.current.committed
            unsafe Unmanaged<Stage>.fromOpaque(ctx).takeUnretainedValue().replyWatch
                .committed(newContent: committed & WLR_SURFACE_STATE_BUFFER.rawValue != 0)
        }, unsafe me)
        unsafe replyDestroy = unsafe tw_listen(&surface.pointee.events.destroy, { ctx, _ in
            guard let ctx = unsafe ctx else { return }
            let stage = unsafe Unmanaged<Stage>.fromOpaque(ctx).takeUnretainedValue()
            stage.replyWatch.disarm()
            stage.stopListeningForReply()
        }, unsafe me)
        unsafe replyWatch.arm(surface, kind: kind, inputAt: inputAt)
    }

    private func stopListeningForReply() {
        if let replyCommit = unsafe replyCommit { unsafe tw_listener_free(replyCommit) }
        if let replyDestroy = unsafe replyDestroy { unsafe tw_listener_free(replyDestroy) }
        unsafe replyCommit = nil; unsafe replyDestroy = nil
    }

    /// A new output's scene: it gets every node there already is, in order.
    /// Each surface's acquire point under explicit sync, for every scene
    /// adopted now or later (nil without it).
    package var acquire: ((UnsafeMutablePointer<wlr_surface>) -> (UnsafeMutablePointer<wlr_drm_syncobj_timeline>?, UInt64))? {
        didSet { for s in scenes { unsafe s.acquire = unsafe acquire } }
    }

    /// Run before the main display's frames are latched, with the vblank
    /// they aim at: the effects' tick. Only the first scene calls it, so one
    /// frame of the main display is one step of every effect.
    package var beforeLatch: ((UInt64) -> Void)?

    package func adopt(_ scene: SurfaceScene) {
        unsafe scene.acquire = unsafe acquire
        scene.replyWatch = replyWatch
        scenes.append(scene)
        carryTick()
        for band in SceneBand.allCases {
            for n in nodes where n.band == band { mirror(n, into: scene) }
        }
    }

    package func drop(_ scene: SurfaceScene) {
        scene.beforeLatch = nil
        scenes.removeAll { $0 === scene }
        for n in nodes { n.parts.removeAll { $0.scene === scene } }
        carryTick()
    }

    /// The first scene (the main display's) runs the tick; no other does.
    private func carryTick() {
        for (i, s) in scenes.enumerated() {
            s.beforeLatch = i == 0 ? { [unowned self] t in self.beforeLatch?(t) } : nil
        }
    }

    private func mirror(_ n: StageNode, into scene: SurfaceScene) {
        guard let node = scene.add(n.content, band: n.band, x: n.x, y: n.y, width: n.width, height: n.height,
                                   alpha: n.alpha) else {
            ServerLog.say("scene \(scene.displayName) is full; a node is missing from it")
            return
        }
        if !n.visible { scene.setVisible(node, false) }
        if n.warp.kind != .none { scene.setWarp(node, n.warp) }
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

    /// Draw `n` through an effect's warp (`.none` to stop).
    package func setWarp(_ n: StageNode, _ w: Warp) {
        guard n.warp != w else { return }
        n.warp = w
        for p in n.parts { p.scene.setWarp(p.node, w) }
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
