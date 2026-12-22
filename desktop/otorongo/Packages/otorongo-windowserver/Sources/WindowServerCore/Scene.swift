// SPDX-License-Identifier: BSD-2-Clause
//
// The scene the present loop reads. The latched arrays, the latch, the
// present-on-damage signature and the render pass are from ADE
// (e329b0c2^/381a0bc4, undertow Scene.swift), relicensed BSD-2-Clause by the
// owner. The node list is new.
//
// Two halves:
//
// - **Nodes**: what the compositor has put on screen, in paint order. A node
//   is a client surface tree (a window, a layer surface, a popup), a texture
//   the compositor drew (a frame, a shadow, the pointer) or a solid fill. The
//   compositor adds, removes and restacks nodes when windows map, unmap and
//   raise, which is off the present path. The order is kept in a
//   preallocated array, so nothing is built per frame. ADE's scene asked the
//   compositor for `filter`ed and `sorted` lists every frame; its allocation
//   bench never saw that, because it measured a synthetic scene.
// - **Entries**: what one frame draws, latched from the nodes into parallel
//   arrays (structure-of-arrays), walked linearly. Latching never calls a
//   client, takes a lock a client holds, or waits; everything it reads was
//   already committed (C2).
//
// Paint order is by band, then by position within the band:
//
//     background, bottom     layer surfaces under everything (wallpaper)
//     windows                shadows, frames and windows, as the compositor
//                            stacks them
//     top, overlay           the menu bar, the Dock
//     popups, inputPopups    menus, then an input method's candidates
//     cursor                 the pointer, over everything
//
// While the session is locked only the `lock` band is drawn, over the lock
// colour: no window, popup or menu bar behind it (ADE HANDOFF §2.101–§2.106).

import CWlroots

/// Where a node is painted, back to front.
package enum SceneBand: UInt8, Sendable, CaseIterable {
    case background, bottom, windows, top, overlay, popups, inputPopups, cursor, lock
}

/// A node in the scene, as its owner holds it.
package struct SceneNode: Hashable, Sendable {
    package let slot: Int32
}

/// What a node shows.
@safe // payload pointers belong to the surface/texture owner; a payload is unsafe-typed, so every use of the pointer is marked `unsafe`
package enum SceneContent {
    /// A client surface and its subsurfaces, with the root at (x, y).
    case surface(UnsafeMutablePointer<wlr_surface>)
    /// A texture the compositor drew, stretched over the node's rectangle.
    case texture(UnsafeMutablePointer<wlr_texture>)
    /// A solid colour over the node's rectangle (straight, not premultiplied).
    case fill(wlr_render_color)
}

@safe // owns its node arrays (sized at init, freed in deinit); indices are checked against the capacity
package final class SurfaceScene: FrameSink {
    // MARK: Nodes (maintained off the present path)

    package let nodeCapacity: Int
    private enum Kind: UInt8 { case free, surface, texture, fill }
    private let kind: UnsafeMutableBufferPointer<Kind>
    private let band: UnsafeMutableBufferPointer<SceneBand>
    private let visible: UnsafeMutableBufferPointer<Bool>
    private let nodeSurface: UnsafeMutableBufferPointer<UnsafeMutablePointer<wlr_surface>?>
    private let nodeTexture: UnsafeMutableBufferPointer<UnsafeMutablePointer<wlr_texture>?>
    private let nodeColour: UnsafeMutableBufferPointer<wlr_render_color>
    private let nodeAlpha: UnsafeMutableBufferPointer<Float>
    /// Bumped whenever a node's content is set, so a texture freed and
    /// reallocated at the same address still counts as a change.
    private let nodeGen: UnsafeMutableBufferPointer<UInt32>
    /// What an effect does to the node as it is drawn (EffectsMath.swift).
    private let nodeWarp: UnsafeMutableBufferPointer<Warp>
    private let nx, ny, nw, nh: UnsafeMutableBufferPointer<Int32>
    /// Node slots in paint order (band, then stacking), `orderCount` long.
    private let order: UnsafeMutableBufferPointer<Int32>
    package private(set) var orderCount = 0
    /// Free slots, a stack.
    private let freeSlots: UnsafeMutableBufferPointer<Int32>
    private var freeCount: Int

    // MARK: Entries (what one frame draws)

    package let capacity: Int
    package private(set) var count = 0
    private let texture: UnsafeMutableBufferPointer<UnsafeMutablePointer<wlr_texture>?>
    /// The client surface an entry came from; nil for the compositor's own.
    /// What presentation-time is told was on screen.
    private let source: UnsafeMutableBufferPointer<UnsafeMutablePointer<wlr_surface>?>
    private let x, y, w, h: UnsafeMutableBufferPointer<Int32>
    /// The part of the buffer drawn (a viewport's crop); an empty box means
    /// the whole texture.
    private let crop: UnsafeMutableBufferPointer<wlr_fbox>
    /// The inverse of the buffer's transform: a client that rendered rotated
    /// says so, and the compositor undoes it.
    private let turn: UnsafeMutableBufferPointer<wl_output_transform>
    /// What the renderer waits for before reading a texture: its buffer's
    /// acquire point, under explicit sync.
    private let waitTimeline: UnsafeMutableBufferPointer<UnsafeMutablePointer<wlr_drm_syncobj_timeline>?>
    private let waitPoint: UnsafeMutableBufferPointer<UInt64>
    private let alpha: UnsafeMutableBufferPointer<Float>
    private let fillOn: UnsafeMutableBufferPointer<Bool>
    private let fill: UnsafeMutableBufferPointer<wlr_render_color>
    /// A client surface's commit count, or a compositor node's generation:
    /// what tells a frame its pixels changed when nothing moved.
    private let gen: UnsafeMutableBufferPointer<UInt32>

    // MARK: Damage

    /// The previous frame's entries, to compare this frame's with.
    private let pTexture: UnsafeMutableBufferPointer<UnsafeMutablePointer<wlr_texture>?>
    private let pSource: UnsafeMutableBufferPointer<UnsafeMutablePointer<wlr_surface>?>
    private let px, py, pw, ph: UnsafeMutableBufferPointer<Int32>
    private let pCrop: UnsafeMutableBufferPointer<wlr_fbox>
    private let pTurn: UnsafeMutableBufferPointer<wl_output_transform>
    private let pAlpha: UnsafeMutableBufferPointer<Float>
    private let pFillOn: UnsafeMutableBufferPointer<Bool>
    private let pFill: UnsafeMutableBufferPointer<wlr_render_color>
    private let pGen: UnsafeMutableBufferPointer<UInt32>
    private var pCount = 0
    private var pExtra: UInt64 = 0
    /// What changed since the last frame drawn, in this output's buffer
    /// pixels: every entry that appeared, went, moved or changed, at its old
    /// and its new place. Kept as a fixed list of boxes, so the latch
    /// allocates nothing; more than fit means the whole output. Only
    /// meaningful after a frame that wasn't `unchanged`, and when
    /// `damageWhole` is false.
    private let damageBoxes: UnsafeMutableBufferPointer<wlr_box>
    private var damageCount = 0
    private let damageRegionStore: UnsafeMutablePointer<pixman_region32_t>
    /// The whole output must be drawn (a new output, a mode or scale change,
    /// the lock, a refused commit, a change nothing else captures).
    package private(set) var damageWhole = true

    // MARK: State

    /// The rectangle of the layout this scene shows (its output's).
    package private(set) var originX: Int32, originY: Int32
    package private(set) var outputWidth: Int32, outputHeight: Int32
    package private(set) var scale: Double
    package private(set) var displayName: String

    /// Only the lock band is drawn, over `lockedColour`.
    package var locked = false {
        didSet { if locked != oldValue { forceNext = true } }
    }
    /// Anything drawn that the entries don't capture (the theme's generation,
    /// the pointer's image): changing it redraws.
    package var extraSignature: UInt64 = 0
    /// Called with the vblank a frame is aimed at, before it is latched: the
    /// effects' tick (Effects.swift). Nil on all but the main display.
    package var beforeLatch: ((UInt64) -> Void)?
    /// The renderer client surfaces' textures are made with, as a frame
    /// draws them (SurfaceRecord). Nil: wlroots' own textures.
    package var renderer: UnsafeMutablePointer<wlr_renderer>?
    /// The acquire point of a surface's current buffer, under explicit sync
    /// (P2.7 sets it). Nil: no waits.
    package var acquire: ((UnsafeMutablePointer<wlr_surface>) -> (UnsafeMutablePointer<wlr_drm_syncobj_timeline>?, UInt64))?
    /// Textures drawn behind an acquire wait, all told.
    package private(set) var acquireWaits = 0

    /// What the last presented frame was, as one number, and whether the next
    /// must be drawn whatever it is (present on damage).
    private var lastSignature: UInt64 = 0
    private var forceNext = true
    /// The earliest input event not yet shown by a frame.
    private var pendingInput: UInt64 = 0
    /// The stage's wait for a surface's reply, and the input this latch's
    /// frame answers.
    package var replyWatch: ReplyWatch?
    private var replyAt: UInt64 = 0
    /// Where the surface tree being walked sits, and how opaque it is drawn.
    /// Instance state, so the walk's C callback needs no context allocation.
    private var walkX: Int32 = 0, walkY: Int32 = 0
    private var walkAlpha: Float = 1

    package init(display: DisplayBox, capacity: Int = 512, nodeCapacity: Int = 256) {
        self.capacity = capacity
        self.nodeCapacity = nodeCapacity
        originX = display.x; originY = display.y
        outputWidth = display.width; outputHeight = display.height
        scale = display.scale
        displayName = display.name

        func buffer<T>(_ n: Int, _ v: T) -> UnsafeMutableBufferPointer<T> {
            let b = UnsafeMutableBufferPointer<T>.allocate(capacity: n)
            unsafe b.initialize(repeating: v)
            return unsafe b
        }
        unsafe kind = unsafe buffer(nodeCapacity, .free)
        unsafe band = unsafe buffer(nodeCapacity, .windows)
        unsafe visible = unsafe buffer(nodeCapacity, false)
        unsafe nodeSurface = unsafe buffer(nodeCapacity, nil)
        unsafe nodeTexture = unsafe buffer(nodeCapacity, nil)
        unsafe nodeColour = unsafe buffer(nodeCapacity, wlr_render_color())
        unsafe nodeAlpha = unsafe buffer(nodeCapacity, 1)
        unsafe nodeGen = unsafe buffer(nodeCapacity, 0)
        unsafe nodeWarp = unsafe buffer(nodeCapacity, Warp.none)
        unsafe nx = unsafe buffer(nodeCapacity, 0); unsafe ny = unsafe buffer(nodeCapacity, 0)
        unsafe nw = unsafe buffer(nodeCapacity, 0); unsafe nh = unsafe buffer(nodeCapacity, 0)
        unsafe order = unsafe buffer(nodeCapacity, 0)
        unsafe freeSlots = unsafe buffer(nodeCapacity, 0)
        for i in 0..<nodeCapacity { unsafe freeSlots[i] = Int32(nodeCapacity - 1 - i) }
        freeCount = nodeCapacity

        unsafe texture = unsafe buffer(capacity, nil)
        unsafe source = unsafe buffer(capacity, nil)
        unsafe x = unsafe buffer(capacity, 0); unsafe y = unsafe buffer(capacity, 0); unsafe w = unsafe buffer(capacity, 0); unsafe h = unsafe buffer(capacity, 0)
        unsafe crop = unsafe buffer(capacity, wlr_fbox())
        unsafe turn = unsafe buffer(capacity, WL_OUTPUT_TRANSFORM_NORMAL)
        unsafe waitTimeline = unsafe buffer(capacity, nil)
        unsafe waitPoint = unsafe buffer(capacity, 0)
        unsafe alpha = unsafe buffer(capacity, 1)
        unsafe fillOn = unsafe buffer(capacity, false)
        unsafe fill = unsafe buffer(capacity, wlr_render_color())
        unsafe gen = unsafe buffer(capacity, 0)
        unsafe pTexture = unsafe buffer(capacity, nil); unsafe pSource = unsafe buffer(capacity, nil)
        unsafe px = unsafe buffer(capacity, 0); unsafe py = unsafe buffer(capacity, 0); unsafe pw = unsafe buffer(capacity, 0); unsafe ph = unsafe buffer(capacity, 0)
        unsafe pCrop = unsafe buffer(capacity, wlr_fbox()); unsafe pTurn = unsafe buffer(capacity, WL_OUTPUT_TRANSFORM_NORMAL)
        unsafe pAlpha = unsafe buffer(capacity, 1); unsafe pFillOn = unsafe buffer(capacity, false); unsafe pFill = unsafe buffer(capacity, wlr_render_color())
        unsafe pGen = unsafe buffer(capacity, 0)
        unsafe damageBoxes = unsafe buffer(64, wlr_box())
        unsafe damageRegionStore = .allocate(capacity: 1)
        unsafe pixman_region32_init(damageRegionStore)
    }

    deinit {
        unsafe kind.deallocate(); unsafe band.deallocate(); unsafe visible.deallocate()
        unsafe nodeSurface.deallocate(); unsafe nodeTexture.deallocate(); unsafe nodeColour.deallocate(); unsafe nodeAlpha.deallocate(); unsafe nodeWarp.deallocate()
        unsafe nx.deallocate(); unsafe ny.deallocate(); unsafe nw.deallocate(); unsafe nh.deallocate()
        unsafe order.deallocate(); unsafe freeSlots.deallocate()
        unsafe texture.deallocate(); unsafe source.deallocate()
        unsafe x.deallocate(); unsafe y.deallocate(); unsafe w.deallocate(); unsafe h.deallocate()
        unsafe crop.deallocate(); unsafe turn.deallocate(); unsafe waitTimeline.deallocate(); unsafe waitPoint.deallocate()
        unsafe alpha.deallocate(); unsafe fillOn.deallocate(); unsafe fill.deallocate(); unsafe gen.deallocate(); unsafe nodeGen.deallocate()
        unsafe pTexture.deallocate(); unsafe pSource.deallocate()
        unsafe px.deallocate(); unsafe py.deallocate(); unsafe pw.deallocate(); unsafe ph.deallocate()
        unsafe pCrop.deallocate(); unsafe pTurn.deallocate(); unsafe pAlpha.deallocate(); unsafe pFillOn.deallocate(); unsafe pFill.deallocate()
        unsafe pGen.deallocate()
        unsafe damageBoxes.deallocate()
        unsafe pixman_region32_fini(damageRegionStore)
        unsafe damageRegionStore.deallocate()
    }

    /// The output moved, or changed mode or scale.
    package func show(_ display: DisplayBox) {
        originX = display.x; originY = display.y
        outputWidth = display.width; outputHeight = display.height
        scale = display.scale
        displayName = display.name
        forceNext = true
    }

    /// Draw the next frame even if nothing in it changed: the output is new,
    /// awake again, refused the last commit, or was asked to (screencopy).
    package func invalidate() { forceNext = true }

    /// The textures of the frame last latched are being destroyed.
    package func forgetEntries() {
        count = 0
        pCount = 0
        forceNext = true
    }

    /// An input event at `time` (monotonic ns): the next frame drawn is the
    /// first that can show its effect.
    package func noteInput(at time: UInt64) {
        if pendingInput == 0 || time < pendingInput { pendingInput = time }
    }

    // MARK: - Nodes

    /// Add a node at the top of `band`, at layout position (x, y). For
    /// textures and fills, `width` and `height` are the rectangle drawn; a
    /// surface's size is its own. Nil when the scene is full.
    @discardableResult
    package func add(_ content: SceneContent, band b: SceneBand, x px: Int32, y py: Int32,
                     width pw: Int32 = 0, height ph: Int32 = 0, alpha a: Float = 1) -> SceneNode? {
        guard freeCount > 0 else { return nil }
        freeCount -= 1
        let s = unsafe Int(freeSlots[freeCount])
        switch content {
        case .surface(let sf): unsafe kind[s] = .surface; unsafe nodeSurface[s] = unsafe sf; unsafe nodeTexture[s] = nil
        case .texture(let t): unsafe kind[s] = .texture; unsafe nodeTexture[s] = unsafe t; unsafe nodeSurface[s] = nil
        case .fill(let c): unsafe kind[s] = .fill; unsafe nodeColour[s] = c; unsafe nodeSurface[s] = nil; unsafe nodeTexture[s] = nil
        }
        unsafe band[s] = b; unsafe visible[s] = true; unsafe nodeAlpha[s] = a; unsafe nodeGen[s] &+= 1
        unsafe nodeWarp[s] = Warp.none
        unsafe nx[s] = px; unsafe ny[s] = py; unsafe nw[s] = pw; unsafe nh[s] = ph
        insert(Int32(s), at: topOf(b))
        return SceneNode(slot: Int32(s))
    }

    /// Take a node out of the scene. Its slot may be reused at once.
    package func remove(_ n: SceneNode) {
        let s = Int(n.slot)
        guard isLive(n), let i = position(of: n.slot) else { return }
        removeOrder(at: i)
        unsafe kind[s] = .free; unsafe nodeSurface[s] = nil; unsafe nodeTexture[s] = nil
        unsafe freeSlots[freeCount] = n.slot
        freeCount += 1
    }

    package func isLive(_ n: SceneNode) -> Bool {
        unsafe n.slot >= 0 && Int(n.slot) < nodeCapacity && kind[Int(n.slot)] != .free
    }

    package func move(_ n: SceneNode, x px: Int32, y py: Int32) {
        guard isLive(n) else { return }
        unsafe nx[Int(n.slot)] = px; unsafe ny[Int(n.slot)] = py
    }

    package func resize(_ n: SceneNode, width pw: Int32, height ph: Int32) {
        guard isLive(n) else { return }
        unsafe nw[Int(n.slot)] = pw; unsafe nh[Int(n.slot)] = ph
    }

    /// Change what a texture or fill node shows (a redrawn frame, a new
    /// pointer image, another colour). A surface node keeps its surface.
    package func set(_ n: SceneNode, _ content: SceneContent) {
        guard isLive(n) else { return }
        let s = Int(n.slot)
        unsafe nodeGen[s] &+= 1
        switch content {
        case .surface(let sf): unsafe kind[s] = .surface; unsafe nodeSurface[s] = unsafe sf; unsafe nodeTexture[s] = nil
        case .texture(let t): unsafe kind[s] = .texture; unsafe nodeTexture[s] = unsafe t; unsafe nodeSurface[s] = nil
        case .fill(let c): unsafe kind[s] = .fill; unsafe nodeColour[s] = c; unsafe nodeSurface[s] = nil; unsafe nodeTexture[s] = nil
        }
    }

    package func setVisible(_ n: SceneNode, _ on: Bool) {
        guard isLive(n) else { return }
        unsafe visible[Int(n.slot)] = on
    }

    /// Draw the node through an effect's warp (`Warp.none` to stop). The
    /// latch applies it; the node's own place and size are untouched.
    package func setWarp(_ n: SceneNode, _ w: Warp) {
        guard isLive(n) else { return }
        unsafe nodeWarp[Int(n.slot)] = w
    }

    package func warp(of n: SceneNode) -> Warp { isLive(n) ? unsafe nodeWarp[Int(n.slot)] : .none }

    package func setAlpha(_ n: SceneNode, _ a: Float) {
        guard isLive(n) else { return }
        unsafe nodeAlpha[Int(n.slot)] = a
    }

    /// To the top of its band.
    package func raise(_ n: SceneNode) {
        guard isLive(n), let i = position(of: n.slot) else { return }
        removeOrder(at: i)
        unsafe insert(n.slot, at: topOf(band[Int(n.slot)]))
    }

    /// To the bottom of its band.
    package func lower(_ n: SceneNode) {
        guard isLive(n), let i = position(of: n.slot) else { return }
        removeOrder(at: i)
        unsafe insert(n.slot, at: bottomOf(band[Int(n.slot)]))
    }

    /// Directly above `other`, which must be in the same band.
    package func place(_ n: SceneNode, above other: SceneNode) {
        guard isLive(n), isLive(other), n != other, unsafe band[Int(n.slot)] == band[Int(other.slot)],
              let i = position(of: n.slot) else { return }
        removeOrder(at: i)
        guard let j = position(of: other.slot) else { return }
        insert(n.slot, at: j + 1)
    }

    /// The nodes in paint order (for tests and diagnostics; allocates).
    package var paintOrder: [SceneNode] { (0..<orderCount).map { unsafe SceneNode(slot: order[$0]) } }

    private func position(of slot: Int32) -> Int? {
        for i in 0..<orderCount where unsafe order[i] == slot { return i }
        return nil
    }

    /// The index just past the last node of `b` or any band below it.
    private func topOf(_ b: SceneBand) -> Int {
        var i = 0
        while unsafe i < orderCount && band[Int(order[i])].rawValue <= b.rawValue { i += 1 }
        return i
    }

    /// The index of the first node of `b` or any band above it.
    private func bottomOf(_ b: SceneBand) -> Int {
        var i = 0
        while unsafe i < orderCount && band[Int(order[i])].rawValue < b.rawValue { i += 1 }
        return i
    }

    private func insert(_ slot: Int32, at i: Int) {
        var k = orderCount
        while k > i { unsafe order[k] = unsafe order[k - 1]; k -= 1 }
        unsafe order[i] = slot
        orderCount += 1
    }

    private func removeOrder(at i: Int) {
        for k in i..<(orderCount - 1) { unsafe order[k] = unsafe order[k + 1] }
        orderCount -= 1
    }

    // MARK: - The latch

    /// Latch the nodes into this frame's entries and compute what is visible.
    /// Linear in the node count and the surfaces their trees hold, and
    /// allocation-free.
    package func latchAndComposite(now: UInt64, target: UInt64) -> FrameStats {
        // The effects move first, so this frame shows where they have got to
        // at the vblank it is aimed at. Nil when there are none to run.
        beforeLatch?(target)
        count = 0
        let inputAt = pendingInput
        pendingInput = 0
        replyAt = 0
        for i in 0..<orderCount {
            let s = unsafe Int(order[i])
            guard unsafe visible[s], unsafe (band[s] == .lock) == locked else { continue }
            curWarp = unsafe nodeWarp[s]
            switch unsafe kind[s] {
            case .surface:
                if let sf = unsafe nodeSurface[s] { unsafe addTree(sf, at: nx[s], ny[s], alpha: nodeAlpha[s]) }
            case .texture:
                guard count < capacity, let t = unsafe nodeTexture[s] else { continue }
                unsafe texture[count] = unsafe t; unsafe source[count] = nil; unsafe crop[count] = wlr_fbox()
                unsafe turn[count] = WL_OUTPUT_TRANSFORM_NORMAL; unsafe waitTimeline[count] = nil
                unsafe alpha[count] = unsafe nodeAlpha[s]; unsafe fillOn[count] = false; unsafe gen[count] = unsafe nodeGen[s]
                unsafe x[count] = unsafe nx[s]; unsafe y[count] = unsafe ny[s]; unsafe w[count] = unsafe nw[s]; unsafe h[count] = unsafe nh[s]
                finishEntry()
            case .fill:
                guard count < capacity else { continue }
                unsafe texture[count] = nil; unsafe source[count] = nil; unsafe waitTimeline[count] = nil
                unsafe fillOn[count] = true; unsafe fill[count] = unsafe nodeColour[s]; unsafe alpha[count] = unsafe nodeAlpha[s]
                unsafe gen[count] = unsafe nodeGen[s]
                unsafe x[count] = unsafe nx[s]; unsafe y[count] = unsafe ny[s]; unsafe w[count] = unsafe nw[s]; unsafe h[count] = unsafe nh[s]
                unsafe crop[count] = wlr_fbox(); unsafe turn[count] = WL_OUTPUT_TRANSFORM_NORMAL
                finishEntry()
            case .free:
                continue
            }
        }
        return finish(inputAt: inputAt)
    }

    /// The cull, the frame's stats, and whether anything a person could see
    /// changed since the last frame presented.
    private func finish(inputAt: UInt64) -> FrameStats {
        let sig = signature()
        let unchanged = !forceNext && sig == lastSignature
        if !unchanged {
            computeDamage(whole: forceNext || extraSignature != pExtra)
            lastSignature = sig; forceNext = false
        }
        var painted: Int32 = 0
        var area: Int64 = 0
        for i in 0..<count {
            let lx = unsafe x[i] &- originX, ly = unsafe y[i] &- originY
            let r = unsafe lx &+ w[i], b = unsafe ly &+ h[i]
            if r <= 0 || b <= 0 || lx >= outputWidth || ly >= outputHeight { continue }
            let cw = min(r, outputWidth) &- max(lx, 0)
            let ch = min(b, outputHeight) &- max(ly, 0)
            if cw > 0 && ch > 0 {
                area &+= Int64(cw) &* Int64(ch)
                painted &+= 1
            }
        }
        return FrameStats(surfaces: painted, damageArea: unchanged ? 0 : area,
                          inputAt: inputAt, unchanged: unchanged, replyAt: replyAt,
                          replyKind: replyWatch?.kind ?? .menu)
    }

    /// Compare this frame's entries with the last drawn frame's, entry by
    /// entry in paint order: an entry that differs in anything drawn damages
    /// its old and its new rectangle; extra entries on either side damage
    /// theirs. Then keep this frame's entries for the next comparison.
    /// Allocation-free in our code (pixman grows its rectangle list itself).
    private func computeDamage(whole: Bool) {
        damageCount = 0
        damageWhole = whole
        if !whole {
            let n = max(count, pCount)
            for i in 0..<n {
                if i >= count { damageOld(i); continue }
                if i >= pCount { damageNew(i); continue }
                if same(i) { continue }
                damageOld(i); damageNew(i)
            }
        }
        for i in 0..<count {
            unsafe pTexture[i] = unsafe texture[i]; unsafe pSource[i] = unsafe source[i]
            unsafe px[i] = unsafe x[i]; unsafe py[i] = unsafe y[i]; unsafe pw[i] = unsafe w[i]; unsafe ph[i] = unsafe h[i]
            unsafe pCrop[i] = unsafe crop[i]; unsafe pTurn[i] = unsafe turn[i]; unsafe pAlpha[i] = unsafe alpha[i]
            unsafe pFillOn[i] = unsafe fillOn[i]; unsafe pFill[i] = unsafe fill[i]; unsafe pGen[i] = unsafe gen[i]
        }
        pCount = count
        pExtra = extraSignature
    }

    @inline(__always)
    private func same(_ i: Int) -> Bool {
        guard unsafe texture[i] == pTexture[i], unsafe source[i] == pSource[i], unsafe gen[i] == pGen[i],
              unsafe x[i] == px[i], unsafe y[i] == py[i], unsafe w[i] == pw[i], unsafe h[i] == ph[i],
              unsafe crop[i].x == pCrop[i].x, unsafe crop[i].y == pCrop[i].y,
              unsafe crop[i].width == pCrop[i].width, unsafe crop[i].height == pCrop[i].height,
              unsafe turn[i] == pTurn[i], unsafe alpha[i] == pAlpha[i], unsafe fillOn[i] == pFillOn[i] else { return false }
        if unsafe fillOn[i] {
            return unsafe fill[i].r == pFill[i].r && fill[i].g == pFill[i].g && fill[i].b == pFill[i].b && fill[i].a == pFill[i].a
        }
        return true
    }

    @inline(__always) private func damageNew(_ i: Int) { unsafe addDamage(box(x[i], y[i], w[i], h[i])) }
    @inline(__always) private func damageOld(_ i: Int) { unsafe addDamage(box(px[i], py[i], pw[i], ph[i])) }

    @inline(__always)
    private func addDamage(_ b: wlr_box) {
        guard b.width > 0, b.height > 0, !damageWhole else { return }
        guard unsafe damageCount < damageBoxes.count else { damageWhole = true; return }
        unsafe damageBoxes[damageCount] = b
        damageCount += 1
    }

    /// The damage as a pixman region, for the render path (pixman grows the
    /// region as it needs; that is the renderer's allocation, not the
    /// latch's).
    package var damage: UnsafePointer<pixman_region32_t> {
        unsafe pixman_region32_clear(damageRegionStore)
        for i in 0..<damageCount {
            let b = unsafe damageBoxes[i]
            unsafe pixman_region32_union_rect(damageRegionStore, damageRegionStore, b.x, b.y, UInt32(b.width), UInt32(b.height))
        }
        return unsafe UnsafePointer(damageRegionStore)
    }

    /// Everything this frame would draw, as one number: each entry's texture,
    /// surface and commit (a texture updated in place keeps its pointer, never
    /// its commit), where it goes, what part, which way up, how opaque, a
    /// fill's colour; plus the output's size and scale, the lock, and
    /// `extraSignature`. Built from what is latched, so a change nobody
    /// reported still redraws.
    private func signature() -> UInt64 {
        var hash = FrameHash()
        hash.add(UInt64(count)); hash.add(locked ? 1 : 0)
        hash.add(UInt64(UInt32(bitPattern: outputWidth))); hash.add(UInt64(UInt32(bitPattern: outputHeight)))
        hash.add(scale.bitPattern); hash.add(extraSignature)
        for i in 0..<count {
            unsafe hash.add(UInt64(UInt(bitPattern: texture[i])))
            if let s = unsafe source[i] { hash.add(UInt64(UInt(bitPattern: s))); unsafe hash.add(UInt64(s.pointee.current.seq)) }
            unsafe hash.add(UInt64(UInt32(bitPattern: x[i])) << 32 | UInt64(UInt32(bitPattern: y[i])))
            unsafe hash.add(UInt64(UInt32(bitPattern: w[i])) << 32 | UInt64(UInt32(bitPattern: h[i])))
            unsafe hash.add(crop[i].x.bitPattern); unsafe hash.add(crop[i].y.bitPattern)
            unsafe hash.add(crop[i].width.bitPattern); unsafe hash.add(crop[i].height.bitPattern)
            unsafe hash.add(UInt64(turn[i].rawValue)); unsafe hash.add(UInt64(alpha[i].bitPattern))
            if unsafe fillOn[i] {
                unsafe hash.add(UInt64(fill[i].r.bitPattern) << 32 | UInt64(fill[i].g.bitPattern))
                unsafe hash.add(UInt64(fill[i].b.bitPattern) << 32 | UInt64(fill[i].a.bitPattern))
            }
        }
        return hash.value
    }

    // MARK: - Surface trees

    /// A surface **and its subsurfaces**, in paint order. wlroots keeps the
    /// tree and its stacking (`place_above`, `place_below`, offsets) and walks
    /// it root to leaves in paint order, which a naive "parent, then children"
    /// gets wrong: a child placed below its parent is painted first (ADE
    /// HANDOFF §2.71; Firefox puts its whole page in a subsurface).
    @inline(__always)
    private func addTree(_ root: UnsafeMutablePointer<wlr_surface>, at ox: Int32, _ oy: Int32, alpha a: Float) {
        walkX = ox; walkY = oy; walkAlpha = a
        unsafe wlr_surface_for_each_surface(root, { surface, sx, sy, data in
            guard let surface = unsafe surface, let data = unsafe data else { return }
            unsafe Unmanaged<SurfaceScene>.fromOpaque(data).takeUnretainedValue().addLeaf(surface, sx, sy)
        }, unsafe Unmanaged.passUnretained(self).toOpaque())
    }

    private func addLeaf(_ s: UnsafeMutablePointer<wlr_surface>, _ sx: Int32, _ sy: Int32) {
        guard count < capacity, let tex = unsafe SurfaceRecord.texture(of: s, renderer: renderer) else { return }
        unsafe texture[count] = unsafe tex
        unsafe source[count] = unsafe s
        unsafe gen[count] = unsafe s.pointee.current.seq
        unsafe alpha[count] = walkAlpha; unsafe fillOn[count] = false
        // The size on screen is the surface's: wlroots has already applied the
        // buffer scale, the transform and a viewport's destination.
        unsafe x[count] = walkX &+ sx; unsafe y[count] = walkY &+ sy
        unsafe w[count] = unsafe s.pointee.current.width; unsafe h[count] = unsafe s.pointee.current.height
        // What part of the buffer: a viewport may crop it (ADE HANDOFF §2.85).
        unsafe wlr_surface_get_buffer_source_box(s, crop.baseAddress! + count)
        unsafe turn[count] = unsafe wlr_output_transform_invert(s.pointee.current.transform)
        if let acquire = unsafe acquire { unsafe (waitTimeline[count], waitPoint[count]) = unsafe acquire(s) } else { unsafe waitTimeline[count] = nil }
        // A reply is shown only if this display draws some of it.
        if let replyWatch, replyWatch.isArmed, unsafe x[count] &- originX < outputWidth, unsafe y[count] &- originY < outputHeight,
           unsafe x[count] &- originX &+ w[count] > 0, unsafe y[count] &- originY &+ h[count] > 0 {
            let at = unsafe replyWatch.take(s)
            if at != 0 { replyAt = at }
        }
        finishEntry()
    }

    /// The warp of the node being latched.
    private var curWarp = Warp.none

    /// The entry at `count` is filled in: keep it, through the node's warp.
    /// A warp turns it into one piece (a scale, a slide's clip) or into
    /// strips (the genie), each with its own destination and a sub-crop of
    /// the source; none when nothing of it is left to show. Strips cost
    /// entries, so when there is not room for them it is one piece.
    /// Allocation-free: pieces are computed one at a time.
    private func finishEntry() {
        guard curWarp.kind != .none else { count += 1; return }
        let i = count
        let r = unsafe Rect(x: x[i], y: y[i], width: w[i], height: h[i])
        var n = curWarp.pieceCount(of: r)
        if n > capacity - i - 1 { n = 1 }
        // The part of the texture drawn: the crop, else all of it.
        var base = unsafe crop[i]
        if base.width <= 0 || base.height <= 0, let t = unsafe texture[i] {
            base = unsafe wlr_fbox(x: 0, y: 0, width: Double(t.pointee.width), height: Double(t.pointee.height))
        }
        let sub = unsafe turn[i] == WL_OUTPUT_TRANSFORM_NORMAL && texture[i] != nil && base.height > 0
        var out = 0
        for k in 0..<n {
            guard let p = curWarp.piece(of: r, k, of: n) else { continue }
            let j = i + out
            if out > 0 {
                unsafe texture[j] = unsafe texture[i]; unsafe source[j] = unsafe source[i]
                unsafe waitTimeline[j] = unsafe waitTimeline[i]; unsafe waitPoint[j] = unsafe waitPoint[i]
                unsafe alpha[j] = unsafe alpha[i]; unsafe fillOn[j] = unsafe fillOn[i]; unsafe fill[j] = unsafe fill[i]
                unsafe gen[j] = unsafe gen[i]; unsafe turn[j] = unsafe turn[i]
            }
            unsafe x[j] = p.x; unsafe y[j] = p.y; unsafe w[j] = p.width; unsafe h[j] = p.height
            if sub {
                unsafe crop[j] = wlr_fbox(x: base.x, y: base.y + base.height * Double(p.v0),
                                          width: base.width, height: base.height * Double(p.v1 - p.v0))
            } else if out > 0 {
                unsafe crop[j] = unsafe crop[i]
            }
            out += 1
        }
        count += out
    }

    // MARK: - Presenting

    /// Tell presentation-time which client surfaces this frame shows, before
    /// the commit (ADE HANDOFF §2.74): wlroots answers their feedback from the
    /// output's present event, but only the compositor knows what was drawn.
    package func markPresented(on output: UnsafeMutablePointer<wlr_output>) {
        for i in 0..<count {
            if let s = unsafe source[i] { unsafe wlr_presentation_surface_textured_on_output(s, output) }
        }
    }

    /// A layout rectangle in this output's buffer pixels.
    @inline(__always)
    package func box(_ lx: Int32, _ ly: Int32, _ lw: Int32, _ lh: Int32) -> wlr_box {
        let r = Self.project(Rect(x: lx, y: ly, width: lw, height: lh), originX: originX, originY: originY, scale: scale)
        return wlr_box(x: r.x, y: r.y, width: r.width, height: r.height)
    }

    /// A layout rectangle in an output's buffer pixels. Edges are rounded,
    /// not the size, so rectangles that touch in the layout still touch on a
    /// scaled output.
    @inline(__always)
    package static func project(_ r: Rect, originX: Int32, originY: Int32, scale: Double) -> Rect {
        if scale == 1 { return Rect(x: r.x &- originX, y: r.y &- originY, width: r.width, height: r.height) }
        let x0 = (Double(r.x &- originX) * scale).rounded(), y0 = (Double(r.y &- originY) * scale).rounded()
        let x1 = (Double(r.x &- originX &+ r.width) * scale).rounded()
        let y1 = (Double(r.y &- originY &+ r.height) * scale).rounded()
        return Rect(x: Int32(x0), y: Int32(y0), width: Int32(x1 - x0), height: Int32(y1 - y0))
    }

    /// What a locked display shows where no lock surface is: a dark slate, so
    /// "locked, nothing drawn" is never mistaken for the desktop.
    package static let lockedColour = wlr_render_color(r: 0.09, g: 0.10, b: 0.13, a: 1)

    /// Draw the latched frame into a wlroots render pass (an opaque pointer).
    /// Separate from the latch: the latch is the CPU work C1 constrains, and
    /// one latch can be both presented and captured.
    package func render(into pass: OpaquePointer, background: wlr_render_color,
                        clip: UnsafePointer<pixman_region32_t>? = nil) {
        var bg = unsafe wlr_render_rect_options()
        unsafe bg.clip = unsafe clip
        unsafe bg.box = wlr_box(x: 0, y: 0, width: Int32((Double(outputWidth) * scale).rounded()),
                         height: Int32((Double(outputHeight) * scale).rounded()))
        unsafe bg.color = locked ? Self.lockedColour : background
        unsafe bg.blend_mode = WLR_RENDER_BLEND_MODE_NONE
        unsafe wlr_render_pass_add_rect(pass, &bg)

        for i in 0..<count {
            if unsafe fillOn[i] {
                var f = unsafe wlr_render_rect_options()
                unsafe f.clip = unsafe clip
                unsafe f.box = unsafe box(x[i], y[i], w[i], h[i])
                let a = unsafe fill[i].a * alpha[i]
                unsafe f.color = unsafe wlr_render_color(r: fill[i].r * a, g: fill[i].g * a, b: fill[i].b * a, a: a)
                unsafe f.blend_mode = WLR_RENDER_BLEND_MODE_PREMULTIPLIED
                unsafe wlr_render_pass_add_rect(pass, &f)
                continue
            }
            guard let tex = unsafe texture[i] else { continue }
            var opts = unsafe wlr_render_texture_options()
            unsafe opts.clip = unsafe clip
            unsafe opts.texture = unsafe tex
            unsafe opts.dst_box = unsafe box(x[i], y[i], w[i], h[i])
            unsafe opts.src_box = unsafe crop[i]
            unsafe opts.transform = unsafe turn[i]
            if let t = unsafe waitTimeline[i] {
                unsafe opts.wait_timeline = unsafe t
                unsafe opts.wait_point = unsafe waitPoint[i]
                acquireWaits &+= 1
            }
            unsafe opts.blend_mode = WLR_RENDER_BLEND_MODE_PREMULTIPLIED
            if unsafe alpha[i] < 1 { unsafe opts.alpha = unsafe UnsafePointer(alpha.baseAddress! + i) }
            unsafe wlr_render_pass_add_texture(pass, &opts)
        }
    }
}

/// FNV-1a over 64-bit words: cheap, allocation-free, enough to tell one frame
/// from the next. A collision skips one changed frame; the next change
/// redraws it.
struct FrameHash {
    var value: UInt64 = 0xcbf2_9ce4_8422_2325
    @inline(__always) mutating func add(_ v: UInt64) { value = (value ^ v) &* 0x0000_0100_0000_01b3 }
}
