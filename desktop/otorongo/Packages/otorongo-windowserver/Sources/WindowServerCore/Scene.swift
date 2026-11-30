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
package enum SceneContent {
    /// A client surface and its subsurfaces, with the root at (x, y).
    case surface(UnsafeMutablePointer<wlr_surface>)
    /// A texture the compositor drew, stretched over the node's rectangle.
    case texture(UnsafeMutablePointer<wlr_texture>)
    /// A solid colour over the node's rectangle (straight, not premultiplied).
    case fill(wlr_render_color)
}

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
            b.initialize(repeating: v)
            return b
        }
        kind = buffer(nodeCapacity, .free)
        band = buffer(nodeCapacity, .windows)
        visible = buffer(nodeCapacity, false)
        nodeSurface = buffer(nodeCapacity, nil)
        nodeTexture = buffer(nodeCapacity, nil)
        nodeColour = buffer(nodeCapacity, wlr_render_color())
        nodeAlpha = buffer(nodeCapacity, 1)
        nodeGen = buffer(nodeCapacity, 0)
        nx = buffer(nodeCapacity, 0); ny = buffer(nodeCapacity, 0)
        nw = buffer(nodeCapacity, 0); nh = buffer(nodeCapacity, 0)
        order = buffer(nodeCapacity, 0)
        freeSlots = buffer(nodeCapacity, 0)
        for i in 0..<nodeCapacity { freeSlots[i] = Int32(nodeCapacity - 1 - i) }
        freeCount = nodeCapacity

        texture = buffer(capacity, nil)
        source = buffer(capacity, nil)
        x = buffer(capacity, 0); y = buffer(capacity, 0); w = buffer(capacity, 0); h = buffer(capacity, 0)
        crop = buffer(capacity, wlr_fbox())
        turn = buffer(capacity, WL_OUTPUT_TRANSFORM_NORMAL)
        waitTimeline = buffer(capacity, nil)
        waitPoint = buffer(capacity, 0)
        alpha = buffer(capacity, 1)
        fillOn = buffer(capacity, false)
        fill = buffer(capacity, wlr_render_color())
        gen = buffer(capacity, 0)
        pTexture = buffer(capacity, nil); pSource = buffer(capacity, nil)
        px = buffer(capacity, 0); py = buffer(capacity, 0); pw = buffer(capacity, 0); ph = buffer(capacity, 0)
        pCrop = buffer(capacity, wlr_fbox()); pTurn = buffer(capacity, WL_OUTPUT_TRANSFORM_NORMAL)
        pAlpha = buffer(capacity, 1); pFillOn = buffer(capacity, false); pFill = buffer(capacity, wlr_render_color())
        pGen = buffer(capacity, 0)
        damageBoxes = buffer(64, wlr_box())
        damageRegionStore = .allocate(capacity: 1)
        pixman_region32_init(damageRegionStore)
    }

    deinit {
        kind.deallocate(); band.deallocate(); visible.deallocate()
        nodeSurface.deallocate(); nodeTexture.deallocate(); nodeColour.deallocate(); nodeAlpha.deallocate()
        nx.deallocate(); ny.deallocate(); nw.deallocate(); nh.deallocate()
        order.deallocate(); freeSlots.deallocate()
        texture.deallocate(); source.deallocate()
        x.deallocate(); y.deallocate(); w.deallocate(); h.deallocate()
        crop.deallocate(); turn.deallocate(); waitTimeline.deallocate(); waitPoint.deallocate()
        alpha.deallocate(); fillOn.deallocate(); fill.deallocate(); gen.deallocate(); nodeGen.deallocate()
        pTexture.deallocate(); pSource.deallocate()
        px.deallocate(); py.deallocate(); pw.deallocate(); ph.deallocate()
        pCrop.deallocate(); pTurn.deallocate(); pAlpha.deallocate(); pFillOn.deallocate(); pFill.deallocate()
        pGen.deallocate()
        damageBoxes.deallocate()
        pixman_region32_fini(damageRegionStore)
        damageRegionStore.deallocate()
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
        let s = Int(freeSlots[freeCount])
        switch content {
        case .surface(let sf): kind[s] = .surface; nodeSurface[s] = sf; nodeTexture[s] = nil
        case .texture(let t): kind[s] = .texture; nodeTexture[s] = t; nodeSurface[s] = nil
        case .fill(let c): kind[s] = .fill; nodeColour[s] = c; nodeSurface[s] = nil; nodeTexture[s] = nil
        }
        band[s] = b; visible[s] = true; nodeAlpha[s] = a; nodeGen[s] &+= 1
        nx[s] = px; ny[s] = py; nw[s] = pw; nh[s] = ph
        insert(Int32(s), at: topOf(b))
        return SceneNode(slot: Int32(s))
    }

    /// Take a node out of the scene. Its slot may be reused at once.
    package func remove(_ n: SceneNode) {
        let s = Int(n.slot)
        guard isLive(n), let i = position(of: n.slot) else { return }
        removeOrder(at: i)
        kind[s] = .free; nodeSurface[s] = nil; nodeTexture[s] = nil
        freeSlots[freeCount] = n.slot
        freeCount += 1
    }

    package func isLive(_ n: SceneNode) -> Bool {
        n.slot >= 0 && Int(n.slot) < nodeCapacity && kind[Int(n.slot)] != .free
    }

    package func move(_ n: SceneNode, x px: Int32, y py: Int32) {
        guard isLive(n) else { return }
        nx[Int(n.slot)] = px; ny[Int(n.slot)] = py
    }

    package func resize(_ n: SceneNode, width pw: Int32, height ph: Int32) {
        guard isLive(n) else { return }
        nw[Int(n.slot)] = pw; nh[Int(n.slot)] = ph
    }

    /// Change what a texture or fill node shows (a redrawn frame, a new
    /// pointer image, another colour). A surface node keeps its surface.
    package func set(_ n: SceneNode, _ content: SceneContent) {
        guard isLive(n) else { return }
        let s = Int(n.slot)
        nodeGen[s] &+= 1
        switch content {
        case .surface(let sf): kind[s] = .surface; nodeSurface[s] = sf; nodeTexture[s] = nil
        case .texture(let t): kind[s] = .texture; nodeTexture[s] = t; nodeSurface[s] = nil
        case .fill(let c): kind[s] = .fill; nodeColour[s] = c; nodeSurface[s] = nil; nodeTexture[s] = nil
        }
    }

    package func setVisible(_ n: SceneNode, _ on: Bool) {
        guard isLive(n) else { return }
        visible[Int(n.slot)] = on
    }

    package func setAlpha(_ n: SceneNode, _ a: Float) {
        guard isLive(n) else { return }
        nodeAlpha[Int(n.slot)] = a
    }

    /// To the top of its band.
    package func raise(_ n: SceneNode) {
        guard isLive(n), let i = position(of: n.slot) else { return }
        removeOrder(at: i)
        insert(n.slot, at: topOf(band[Int(n.slot)]))
    }

    /// To the bottom of its band.
    package func lower(_ n: SceneNode) {
        guard isLive(n), let i = position(of: n.slot) else { return }
        removeOrder(at: i)
        insert(n.slot, at: bottomOf(band[Int(n.slot)]))
    }

    /// Directly above `other`, which must be in the same band.
    package func place(_ n: SceneNode, above other: SceneNode) {
        guard isLive(n), isLive(other), n != other, band[Int(n.slot)] == band[Int(other.slot)],
              let i = position(of: n.slot) else { return }
        removeOrder(at: i)
        guard let j = position(of: other.slot) else { return }
        insert(n.slot, at: j + 1)
    }

    /// The nodes in paint order (for tests and diagnostics; allocates).
    package var paintOrder: [SceneNode] { (0..<orderCount).map { SceneNode(slot: order[$0]) } }

    private func position(of slot: Int32) -> Int? {
        for i in 0..<orderCount where order[i] == slot { return i }
        return nil
    }

    /// The index just past the last node of `b` or any band below it.
    private func topOf(_ b: SceneBand) -> Int {
        var i = 0
        while i < orderCount && band[Int(order[i])].rawValue <= b.rawValue { i += 1 }
        return i
    }

    /// The index of the first node of `b` or any band above it.
    private func bottomOf(_ b: SceneBand) -> Int {
        var i = 0
        while i < orderCount && band[Int(order[i])].rawValue < b.rawValue { i += 1 }
        return i
    }

    private func insert(_ slot: Int32, at i: Int) {
        var k = orderCount
        while k > i { order[k] = order[k - 1]; k -= 1 }
        order[i] = slot
        orderCount += 1
    }

    private func removeOrder(at i: Int) {
        for k in i..<(orderCount - 1) { order[k] = order[k + 1] }
        orderCount -= 1
    }

    // MARK: - The latch

    /// Latch the nodes into this frame's entries and compute what is visible.
    /// Linear in the node count and the surfaces their trees hold, and
    /// allocation-free.
    package func latchAndComposite(now: UInt64, target: UInt64) -> FrameStats {
        count = 0
        let inputAt = pendingInput
        pendingInput = 0
        replyAt = 0
        for i in 0..<orderCount {
            let s = Int(order[i])
            guard visible[s], (band[s] == .lock) == locked else { continue }
            switch kind[s] {
            case .surface:
                if let sf = nodeSurface[s] { addTree(sf, at: nx[s], ny[s], alpha: nodeAlpha[s]) }
            case .texture:
                guard count < capacity, let t = nodeTexture[s] else { continue }
                texture[count] = t; source[count] = nil; crop[count] = wlr_fbox()
                turn[count] = WL_OUTPUT_TRANSFORM_NORMAL; waitTimeline[count] = nil
                alpha[count] = nodeAlpha[s]; fillOn[count] = false; gen[count] = nodeGen[s]
                x[count] = nx[s]; y[count] = ny[s]; w[count] = nw[s]; h[count] = nh[s]
                count += 1
            case .fill:
                guard count < capacity else { continue }
                texture[count] = nil; source[count] = nil; waitTimeline[count] = nil
                fillOn[count] = true; fill[count] = nodeColour[s]; alpha[count] = nodeAlpha[s]
                gen[count] = nodeGen[s]
                x[count] = nx[s]; y[count] = ny[s]; w[count] = nw[s]; h[count] = nh[s]
                count += 1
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
            let lx = x[i] &- originX, ly = y[i] &- originY
            let r = lx &+ w[i], b = ly &+ h[i]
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
            pTexture[i] = texture[i]; pSource[i] = source[i]
            px[i] = x[i]; py[i] = y[i]; pw[i] = w[i]; ph[i] = h[i]
            pCrop[i] = crop[i]; pTurn[i] = turn[i]; pAlpha[i] = alpha[i]
            pFillOn[i] = fillOn[i]; pFill[i] = fill[i]; pGen[i] = gen[i]
        }
        pCount = count
        pExtra = extraSignature
    }

    @inline(__always)
    private func same(_ i: Int) -> Bool {
        guard texture[i] == pTexture[i], source[i] == pSource[i], gen[i] == pGen[i],
              x[i] == px[i], y[i] == py[i], w[i] == pw[i], h[i] == ph[i],
              crop[i].x == pCrop[i].x, crop[i].y == pCrop[i].y,
              crop[i].width == pCrop[i].width, crop[i].height == pCrop[i].height,
              turn[i] == pTurn[i], alpha[i] == pAlpha[i], fillOn[i] == pFillOn[i] else { return false }
        if fillOn[i] {
            return fill[i].r == pFill[i].r && fill[i].g == pFill[i].g && fill[i].b == pFill[i].b && fill[i].a == pFill[i].a
        }
        return true
    }

    @inline(__always) private func damageNew(_ i: Int) { addDamage(box(x[i], y[i], w[i], h[i])) }
    @inline(__always) private func damageOld(_ i: Int) { addDamage(box(px[i], py[i], pw[i], ph[i])) }

    @inline(__always)
    private func addDamage(_ b: wlr_box) {
        guard b.width > 0, b.height > 0, !damageWhole else { return }
        guard damageCount < damageBoxes.count else { damageWhole = true; return }
        damageBoxes[damageCount] = b
        damageCount += 1
    }

    /// The damage as a pixman region, for the render path (pixman grows the
    /// region as it needs; that is the renderer's allocation, not the
    /// latch's).
    package var damage: UnsafePointer<pixman_region32_t> {
        pixman_region32_clear(damageRegionStore)
        for i in 0..<damageCount {
            let b = damageBoxes[i]
            pixman_region32_union_rect(damageRegionStore, damageRegionStore, b.x, b.y, UInt32(b.width), UInt32(b.height))
        }
        return UnsafePointer(damageRegionStore)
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
            hash.add(UInt64(UInt(bitPattern: texture[i])))
            if let s = source[i] { hash.add(UInt64(UInt(bitPattern: s))); hash.add(UInt64(s.pointee.current.seq)) }
            hash.add(UInt64(UInt32(bitPattern: x[i])) << 32 | UInt64(UInt32(bitPattern: y[i])))
            hash.add(UInt64(UInt32(bitPattern: w[i])) << 32 | UInt64(UInt32(bitPattern: h[i])))
            hash.add(crop[i].x.bitPattern); hash.add(crop[i].y.bitPattern)
            hash.add(crop[i].width.bitPattern); hash.add(crop[i].height.bitPattern)
            hash.add(UInt64(turn[i].rawValue)); hash.add(UInt64(alpha[i].bitPattern))
            if fillOn[i] {
                hash.add(UInt64(fill[i].r.bitPattern) << 32 | UInt64(fill[i].g.bitPattern))
                hash.add(UInt64(fill[i].b.bitPattern) << 32 | UInt64(fill[i].a.bitPattern))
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
        wlr_surface_for_each_surface(root, { surface, sx, sy, data in
            guard let surface, let data else { return }
            Unmanaged<SurfaceScene>.fromOpaque(data).takeUnretainedValue().addLeaf(surface, sx, sy)
        }, Unmanaged.passUnretained(self).toOpaque())
    }

    private func addLeaf(_ s: UnsafeMutablePointer<wlr_surface>, _ sx: Int32, _ sy: Int32) {
        guard count < capacity, let tex = SurfaceRecord.texture(of: s, renderer: renderer) else { return }
        texture[count] = tex
        source[count] = s
        gen[count] = s.pointee.current.seq
        alpha[count] = walkAlpha; fillOn[count] = false
        // The size on screen is the surface's: wlroots has already applied the
        // buffer scale, the transform and a viewport's destination.
        x[count] = walkX &+ sx; y[count] = walkY &+ sy
        w[count] = s.pointee.current.width; h[count] = s.pointee.current.height
        // What part of the buffer: a viewport may crop it (ADE HANDOFF §2.85).
        wlr_surface_get_buffer_source_box(s, crop.baseAddress! + count)
        turn[count] = wlr_output_transform_invert(s.pointee.current.transform)
        if let acquire { (waitTimeline[count], waitPoint[count]) = acquire(s) } else { waitTimeline[count] = nil }
        // A reply is shown only if this display draws some of it.
        if let replyWatch, replyWatch.isArmed, x[count] &- originX < outputWidth, y[count] &- originY < outputHeight,
           x[count] &- originX &+ w[count] > 0, y[count] &- originY &+ h[count] > 0 {
            let at = replyWatch.take(s)
            if at != 0 { replyAt = at }
        }
        count += 1
    }

    // MARK: - Presenting

    /// Tell presentation-time which client surfaces this frame shows, before
    /// the commit (ADE HANDOFF §2.74): wlroots answers their feedback from the
    /// output's present event, but only the compositor knows what was drawn.
    package func markPresented(on output: UnsafeMutablePointer<wlr_output>) {
        for i in 0..<count {
            if let s = source[i] { wlr_presentation_surface_textured_on_output(s, output) }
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
        var bg = wlr_render_rect_options()
        bg.clip = clip
        bg.box = wlr_box(x: 0, y: 0, width: Int32((Double(outputWidth) * scale).rounded()),
                         height: Int32((Double(outputHeight) * scale).rounded()))
        bg.color = locked ? Self.lockedColour : background
        bg.blend_mode = WLR_RENDER_BLEND_MODE_NONE
        wlr_render_pass_add_rect(pass, &bg)

        for i in 0..<count {
            if fillOn[i] {
                var f = wlr_render_rect_options()
                f.clip = clip
                f.box = box(x[i], y[i], w[i], h[i])
                let a = fill[i].a * alpha[i]
                f.color = wlr_render_color(r: fill[i].r * a, g: fill[i].g * a, b: fill[i].b * a, a: a)
                f.blend_mode = WLR_RENDER_BLEND_MODE_PREMULTIPLIED
                wlr_render_pass_add_rect(pass, &f)
                continue
            }
            guard let tex = texture[i] else { continue }
            var opts = wlr_render_texture_options()
            opts.clip = clip
            opts.texture = tex
            opts.dst_box = box(x[i], y[i], w[i], h[i])
            opts.src_box = crop[i]
            opts.transform = turn[i]
            if let t = waitTimeline[i] {
                opts.wait_timeline = t
                opts.wait_point = waitPoint[i]
                acquireWaits &+= 1
            }
            opts.blend_mode = WLR_RENDER_BLEND_MODE_PREMULTIPLIED
            if alpha[i] < 1 { opts.alpha = UnsafePointer(alpha.baseAddress! + i) }
            wlr_render_pass_add_texture(pass, &opts)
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
