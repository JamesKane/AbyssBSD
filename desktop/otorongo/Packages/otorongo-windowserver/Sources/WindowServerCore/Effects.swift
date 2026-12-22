// SPDX-License-Identifier: BSD-2-Clause
//
// Window effects (PHASE6 S4): the scale or genie into the Dock, the sheet's
// slide and Exposé. docs/EFFECTS.md has the budgets and what to bench.
//
// How it runs:
//
// - **Visual only.** `minimized`, the suspended state, focus and the listing
//   change at once, as before; an effect only draws the window on its way.
//   So no existing rule changed its meaning, and the tests that look at
//   state need not wait for a frame.
// - **Driven by the frame clock.** The main display's scene calls
//   `effectsTick(target)` before it latches each frame, with the vblank that
//   frame is aimed at (Stage.beforeLatch). With no effect running that call
//   is one comparison; nothing sleeps, polls or sets a timer.
// - **A warp on the nodes.** The effect gives each node of a window a `Warp`
//   (EffectsMath.swift), which the latch applies as it builds entries. The
//   window's real place, the hit-testing and the client's own size are
//   untouched, so an effect can be turned round part way without a jump.
// - **`reduce-effects`** (`OTO_REDUCE_EFFECTS`, `--reduce-effects`): every
//   duration is zero, and then no effect is made at all.
//
// The tick runs on the frame path, and what it does each frame allocates
// nothing: it sets warps on nodes that exist. Starting and ending an effect
// does allocate (a small object, a texture for Exposé's label); that is once
// per effect, not per frame.

@_spi(Otorongo) import CoreGraphics
@_spi(Otorongo) import Appearance
import CWlroots
import CXkb

#if canImport(Glibc)
import Glibc
#endif

/// One window on its way: a value `v` that is 0 with the window at rest and 1
/// with it as far along as the effect goes (in the Dock tile, fully raised
/// into its parent's title bar, in its Exposé slot).
final class WindowEffect {
    enum Kind {
        case dock(genie: Bool, target: Rect)
        case expose(slot: Rect)
        /// A sheet: clipped at `clipY`, and `travel` (negative) from its place at v = 1.
        case sheet(clipY: Int32, travel: Int32)

        var traceName: String {
            switch self {
            case .dock(let genie, _): return genie ? "genie" : "scale"
            case .expose: return "expose"
            case .sheet: return "sheet"
            }
        }
    }

    weak var window: Toplevel?
    let kind: Kind
    /// The window as it is at rest, frame included.
    let from: Rect
    var tween: Tween
    /// Exposé's windows stay in their slots until it is closed.
    let persistent: Bool

    init(window: Toplevel, kind: Kind, from: Rect, tween: Tween, persistent: Bool = false) {
        self.window = window; self.kind = kind; self.from = from; self.tween = tween; self.persistent = persistent
    }

    func warp(at v: Float) -> Warp {
        switch kind {
        case .dock(let genie, let target):
            return genie ? .genie(from: from, to: target, t: v) : .scale(from: from, to: target, t: v)
        case .expose(let slot):
            return .scale(from: from, to: slot, t: v)
        case .sheet(let clipY, let travel):
            return .slide(clipY: clipY, dy: Int32((Float(travel) * v).rounded()))
        }
    }

    /// The effect has nothing more to draw: it ended at rest, or it is a
    /// flight into the Dock that has arrived. Exposé's open state is not done.
    func isDone(at now: UInt64) -> Bool {
        guard tween.finished(at: now) else { return false }
        return tween.to == 0 || !persistent
    }
}

extension Compositor {
    /// Key names (xkb's, `F9`, `F3`) from a comma-separated environment
    /// variable, or `default`; a name xkb does not know is left out.
    static func keysyms(fromEnvironment name: String, default fallback: String) -> [UInt32] {
        let value = unsafe getenv(name).map { unsafe String(cString: $0) } ?? fallback
        return keysyms(value.isEmpty ? fallback : value)
    }

    static func keysyms(_ list: String) -> [UInt32] {
        list.split(separator: ",").compactMap { part in
            let name = part.trimmingCharacters(in: .whitespaces)
            let sym = unsafe xkb_keysym_from_name(name, XKB_KEYSYM_NO_FLAGS)
            return sym == 0 ? nil : sym
        }
    }

    // MARK: - The tick

    /// Step every effect to the vblank `now` the next frame is aimed at.
    /// Called by the main display's scene before it latches (and by tests,
    /// with a time of their own).
    package func effectsTick(_ now: UInt64) {
        if !menuFades.isEmpty { fadeMenus(now) }
        guard !windowEffects.isEmpty else { return }
        var i = 0
        while i < windowEffects.count {
            let e = windowEffects[i]
            guard let t = e.window, t.mapped else {
                windowEffects.remove(at: i)
                continue
            }
            apply(e, e.tween.value(at: now), to: t)
            if e.isDone(at: now) {
                windowEffects.remove(at: i)
                finish(e, t)
            } else {
                i += 1
            }
        }
    }

    /// Whether any effect is running (what the idle cost depends on).
    package var effectsRunning: Bool { !windowEffects.isEmpty || !menuFades.isEmpty }
    /// The effects that ever started (a witness for the tests).
    package var effectsStartedCount: Int { effectsStarted }

    /// Hold every effect running at `v` (0 at rest, 1 all the way) for as
    /// long as it lasts: a frame frozen part way, for a screenshot
    /// (`oto-livescene --effect`) or a test. Clears itself when the effect
    /// is ended or turned round by anything else.
    package func pinEffects(at v: Float) {
        for e in windowEffects { e.tween = Tween(from: v, to: v, start: 0, duration: UInt64.max / 2) }
        effectsTick(Mono.now())
    }

    /// What `t`'s effect is drawing now, for the tests: its warp, or none.
    package func warp(of t: Toplevel) -> Warp { t.surfaceNode?.warp ?? .none }

    /// Give every node of `t` (and, for Exposé, of the sheets hanging from
    /// it) the warp `w`. Walks the nodes where they are: no array is made,
    /// so a tick allocates nothing.
    private func setWarp(_ w: Warp, on t: Toplevel, withSheets: Bool) {
        for n in t.shadowNodes { stage.setWarp(n, w) }
        if let n = t.surfaceNode { stage.setWarp(n, w) }
        if let n = t.titleNode { stage.setWarp(n, w) }
        if let n = t.gripNode { stage.setWarp(n, w) }
        guard withSheets else { return }
        for a in attachments where a.parent === t {
            if let s = a.sheet, s.mapped { setWarp(w, on: s, withSheets: true) }
        }
    }

    private func apply(_ e: WindowEffect, _ v: Float, to t: Toplevel) {
        var withSheets = false
        if case .expose = e.kind { withSheets = true }
        setWarp(e.warp(at: v), on: t, withSheets: withSheets)
    }

    private func clearWarp(of t: Toplevel, sheets: Bool) { setWarp(.none, on: t, withSheets: sheets) }

    private func isExpose(_ e: WindowEffect) -> Bool { if case .expose = e.kind { return true } else { return false } }

    private func start(_ e: WindowEffect, now: UInt64) {
        guard let t = e.window else { return }
        t.effect = e
        if case .dock(let genie, _) = e.kind, genie { t.hideShadow = true }
        windowEffects.append(e)
        effectsStarted += 1
        ServerLog.trace("effect start \(e.kind.traceName) \(t.id)")
        apply(e, e.tween.value(at: now), to: t)
    }

    private func finish(_ e: WindowEffect, _ t: Toplevel) {
        ServerLog.trace("effect done \(e.kind.traceName) \(t.id)")
        clearWarp(of: t, sheets: isExpose(e))
        t.effect = nil
        t.hideShadow = false
        refreshArt(t)
        if case .expose = e.kind { exposeWindowDone() }
    }

    /// `t` is going: drop its effect without touching nodes that are going too.
    func dropEffect(of t: Toplevel) {
        guard let e = t.effect else { return }
        windowEffects.removeAll { $0 === e }
        t.effect = nil
        t.hideShadow = false
        exposeForget(t)
    }

    /// Stop `t`'s effect where it is and put the window back, drawn at rest.
    private func cancelEffect(of t: Toplevel) {
        guard let e = t.effect else { return }
        dropEffect(of: t)
        clearWarp(of: t, sheets: isExpose(e))
        refreshArt(t)
    }

    // MARK: - Minimise: scale or genie into the Dock

    /// Where `t` goes when it is minimised: the rectangle the Dock gave it
    /// (foreign-toplevel `set_rectangle`), else an estimate at the Dock.
    func minimiseTarget(for t: Toplevel) -> Rect {
        if let a = t.minimizeAnchor {
            // Where the Dock's surface is now, not where it was told: a Dock that has gone (or
            // is not up yet) leaves the estimate below.
            if let layer = a.layer, layer.mapped, layers.contains(where: { $0 === layer }) {
                return Rect(x: layer.rect.x + a.x, y: layer.rect.y + a.y, width: a.width, height: a.height)
            }
        } else if let r = t.minimizeTarget {
            return r
        }
        let d = layout.display(for: t.windowRect) ?? layout.main ?? DisplayBox(name: "", x: 0, y: 0, width: 1, height: 1)
        let dock = layers.first { $0.isDock && $0.mapped }?.rect
        return MinimiseTarget.estimate(dock: dock, display: d.rect)
    }

    /// `t` has just been minimised (`toTile`) or restored. A window that is
    /// already on its way is turned round from where it is.
    func beginDockEffect(_ t: Toplevel, toTile: Bool) {
        let ns = effectSettings.minimise
        guard ns > 0, t.mapped else { return }
        let now = Mono.now()
        if let e = t.effect, case .dock = e.kind {
            e.tween.retarget(to: toTile ? 1 : 0, now: now, duration: ns)
            return
        }
        // A window whose frame is not up (nothing to show) has nothing to fly.
        guard unsafe wlr_surface_has_buffer(t.surface) else { return }
        cancelEffect(of: t)
        let genie = effectSettings.style == .genie
        let e = WindowEffect(window: t, kind: .dock(genie: genie, target: minimiseTarget(for: t)), from: t.windowRect,
                             tween: Tween(from: toTile ? 0 : 1, to: toTile ? 1 : 0, start: now, duration: ns))
        start(e, now: now)
    }

    /// The Dock says where `t`'s tile is (the surface it names is its own).
    func setMinimiseTarget(_ t: Toplevel, surface: UnsafeMutablePointer<wlr_surface>?, x: Int32, y: Int32,
                           width: Int32, height: Int32) {
        // A zero rectangle takes it back, as the protocol says.
        guard width > 0, height > 0 else { t.minimizeTarget = nil; t.minimizeAnchor = nil; return }
        guard let layer = layers.first(where: { unsafe $0.surface == surface }) else { return }
        t.minimizeTarget = nil
        t.minimizeAnchor = MinimiseAnchor(layer: layer, x: x, y: y, width: width, height: height)
    }

    // MARK: - Sheets: slide down from the title bar

    /// `t` is a sheet that has appeared (it mapped hanging from its parent, or
    /// was hung from it once mapped): it slides down out of the parent's
    /// title bar. Its place is already final; only its drawing is clipped.
    func sheetAppeared(_ t: Toplevel) {
        let ns = effectSettings.sheet
        guard ns > 0, t.mapped, t.effect == nil, let a = attachment(ofSheet: t), a.edge == 1 || a.edge == 0,
              let p = a.parent, p.mapped, !p.concealed, unsafe wlr_surface_has_buffer(t.surface) else { return }
        let r = t.windowRect
        let now = Mono.now()
        let e = WindowEffect(window: t, kind: .sheet(clipY: r.y, travel: -r.height), from: r,
                             tween: Tween(from: 1, to: 0, start: now, duration: ns))
        start(e, now: now)
    }

    // MARK: - Menus: fade out

    /// `p` has just closed: draw what it last showed, and its shadow, going
    /// from opaque to clear over ~0.15 s. False when it just goes (reduce
    /// effects, or it never had a picture). The picture is a texture taken
    /// from the surface's record before the client's null commit loses it.
    func startMenuFade(_ p: PopupSurface) -> Bool {
        let ns = effectSettings.menuFade
        guard ns > 0, let node = p.node, let pic = unsafe SurfaceRecord.takePicture(of: p.surface),
              unsafe pic.width > 0, unsafe pic.height > 0 else { return false }
        var nodes = p.shadowNodes
        nodes.append(unsafe stage.add(.texture(pic.texture), band: .popups, x: node.x, y: node.y,
                                      width: unsafe pic.width, height: unsafe pic.height))
        let now = Mono.now()
        let f = unsafe MenuFade(nodes: nodes, texture: pic.texture, tween: Tween(from: 1, to: 0, start: now, duration: ns))
        menuFades.append(f)
        menuFadesStarted += 1
        return true
    }

    private func fadeMenus(_ now: UInt64) {
        var i = 0
        while i < menuFades.count {
            let f = menuFades[i]
            let a = f.tween.value(at: now)
            for n in f.nodes { stage.setAlpha(n, a) }
            if f.tween.finished(at: now) {
                menuFades.remove(at: i)
                for n in f.nodes { stage.remove(n) }
                unsafe wlr_texture_destroy(f.texture)
            } else {
                i += 1
            }
        }
    }

    /// The fading menus go at once.
    func dropMenuFades() {
        for f in menuFades {
            for n in f.nodes { stage.remove(n) }
            unsafe wlr_texture_destroy(f.texture)
        }
        menuFades.removeAll(keepingCapacity: true)
    }

    /// What the menu fades have drawn at `now` (for the tests).
    package var menusFading: Int { menuFades.count }

    // MARK: - Exposé

    /// F9: show every window of the display the pointer is on, or put them back.
    package func toggleExpose() {
        if let e = expose, !e.closing { exposeDismiss(); return }
        guard expose == nil, !locked else { return }
        let ns = effectSettings.expose
        let at = seat.map { (Double($0.cursorX), Double($0.cursorY)) } ?? (0, 0)
        guard let d = layout.displays.first(where: { $0.contains(at.0, at.1) }) ?? layout.main else { return }
        let windows = toplevels.filter { t in
            guard t.mapped, !t.concealed, unsafe wlr_surface_has_buffer(t.surface), attachment(ofSheet: t) == nil,
                  !isShellWindow(t), !t.fullscreen else { return false }
            return layout.display(for: t.windowRect)?.name == d.name
        }.sorted { $0.id < $1.id }
        guard !windows.isEmpty else { return }
        for w in windows { cancelEffect(of: w) }
        let area = exposeArea(on: d)
        let placed = ExposeLayout.arrange(windows.map { ExposeLayout.Item(id: $0.id, width: $0.windowRect.width,
                                                                       height: $0.windowRect.height) }, in: area)
        let now = Mono.now()
        var slots: [Expose.Slot] = []
        for w in windows {
            guard let r = placed[w.id] else { continue }
            slots.append(Expose.Slot(id: w.id, home: w.windowRect, rect: r))
        }
        guard !slots.isEmpty else { return }
        let x = Expose(display: d.name, slots: slots)
        expose = x
        exposeOpens += 1
        for s in slots {
            guard let w = windows.first(where: { $0.id == s.id }) else { continue }
            let e = WindowEffect(window: w, kind: .expose(slot: s.rect), from: s.home,
                                 tween: Tween(from: 0, to: 1, start: now, duration: ns), persistent: true)
            start(e, now: now)
        }
        ServerLog.say("expose: \(slots.count) window(s) on \(d.name)")
        for s in slots { ServerLog.trace("expose slot \(s.id) \(s.rect.x) \(s.rect.y) \(s.rect.width) \(s.rect.height)") }
        seat?.exposeOpened()
    }

    /// The part of the display Exposé lays out in: what the menu bar leaves, less the Dock.
    func exposeArea(on d: DisplayBox) -> Rect {
        var a = usableArea(of: d)
        if let dock = layers.first(where: { $0.isDock && $0.mapped })?.rect, dock.width >= dock.height,
           dock.y > a.y, dock.y < a.y + a.height {
            a.height = dock.y - a.y
        }
        return a
    }

    /// Escape, F9 again or a click on nothing: the windows go home.
    package func exposeDismiss() {
        guard let x = expose, !x.closing else { return }
        x.closing = true
        ServerLog.trace("expose close")
        exposeClearHover()
        let now = Mono.now(), ns = effectSettings.expose
        var finishedNow: [Toplevel] = []
        for w in toplevels {
            guard let e = w.effect, case .expose = e.kind else { continue }
            if ns == 0 { finishedNow.append(w) } else { e.tween.retarget(to: 0, now: now, duration: ns) }
        }
        for w in finishedNow { cancelEffect(of: w) }
        if ns == 0 || (expose?.slots.isEmpty ?? true) { expose = nil }
        seat?.exposeClosed()
    }

    /// An Exposé window is back at rest; the last one ends it.
    func exposeWindowDone() {
        guard let x = expose, x.closing else { return }
        if !toplevels.contains(where: { if let e = $0.effect, case .expose = e.kind { return true } else { return false } }) {
            expose = nil
        }
    }

    func exposeForget(_ t: Toplevel) {
        guard let x = expose else { return }
        x.slots.removeAll { $0.id == t.id }
        if x.hovered == t.id { exposeClearHover() }
        if x.slots.isEmpty { expose = nil; seat?.exposeClosed() }
    }

    /// Exposé's picture of where the pointer is: the slot under it is
    /// outlined and its window's title is shown under it.
    package func exposeHover(_ px: Double, _ py: Double) {
        guard let x = expose, !x.closing else { return }
        let hit = ExposeLayout.slot(at: px, py, in: x.slots.map { ($0.id, $0.rect) })
        guard hit != x.hovered else { return }
        exposeClearHover()
        x.hovered = hit
        guard let id = hit, let s = x.slots.first(where: { $0.id == id }),
              let t = toplevels.first(where: { $0.id == id }) else { return }
        exposeHighlight(s.rect, title: (t.title?.isEmpty == false ? t.title : t.appID) ?? "", on: x)
    }

    /// A click while Exposé is open: on a window, go to it; anywhere else, go back.
    package func exposeClick(_ px: Double, _ py: Double) {
        guard let x = expose, !x.closing else { return }
        let hit = ExposeLayout.slot(at: px, py, in: x.slots.map { ($0.id, $0.rect) })
        let picked = hit.flatMap { id in toplevels.first { $0.id == id } }
        exposeDismiss()
        if let t = picked {
            ServerLog.trace("expose pick \(t.id) title=\(t.title ?? "")")
            exposePicks += 1
            activate(window: t)
        }
    }

    /// The slot of window `t` while Exposé is open (for the tests).
    package func exposeSlot(of t: Toplevel) -> Rect? { expose?.slots.first { $0.id == t.id }?.rect }
    package var exposeIsOpen: Bool { expose != nil && expose?.closing == false }
    package var exposeHovered: UInt32? { expose?.hovered }

    func exposeClearHover() {
        guard let x = expose else { return }
        for n in x.outline { stage.remove(n) }
        x.outline = []
        if let n = x.label { stage.remove(n) }
        x.label = nil
        if let tex = unsafe x.labelTexture { unsafe wlr_texture_destroy(tex) }
        unsafe x.labelTexture = nil
        x.hovered = nil
    }

    private func exposeHighlight(_ r: Rect, title: String, on x: Expose) {
        // Jaguar's selection blue, three points thick, round the slot.
        let c = wlr_render_color(r: 0.24, g: 0.45, b: 0.86, a: 1)
        let b: Int32 = 3
        for box in [Rect(x: r.x - b, y: r.y - b, width: r.width + 2 * b, height: b),
                    Rect(x: r.x - b, y: r.y + r.height, width: r.width + 2 * b, height: b),
                    Rect(x: r.x - b, y: r.y, width: b, height: r.height),
                    Rect(x: r.x + r.width, y: r.y, width: b, height: r.height)] {
            x.outline.append(stage.add(.fill(c), band: .windows, x: box.x, y: box.y, width: box.width, height: box.height))
        }
        guard !title.isEmpty, let bitmap = Self.exposeLabel(title, scale: scale), let tex = unsafe art.upload(bitmap) else { return }
        unsafe x.labelTexture = unsafe tex
        let w = Int32((Double(bitmap.width) / Double(scale)).rounded()), h = Int32((Double(bitmap.height) / Double(scale)).rounded())
        x.label = unsafe stage.add(.texture(tex), band: .windows, x: r.x + (r.width - w) / 2, y: r.y + r.height + b + 4,
                                   width: w, height: h)
    }

    /// The title under the window the pointer is over: a light plate with the
    /// title bar's own text. Composed: Jaguar has no Exposé to copy.
    static func exposeLabel(_ title: String, scale: CGFloat) -> ArtBitmap? {
        let text = FrameArt.titleLayout(title, width: 360)
        guard !text.text.isEmpty else { return nil }
        let w: CGFloat = 360, h: CGFloat = 22
        let c = Art.canvas(Int((w * scale).rounded(.up)), Int((h * scale).rounded(.up)))
        c.scaleBy(x: scale, y: scale)
        c.setFillColor(red: 1, green: 1, blue: 1, alpha: 0.88)
        unsafe c.addPath(CGPath(roundedRect: CGRect(x: 0, y: 0, width: w, height: h), cornerWidth: 11, cornerHeight: 11, transform: nil))
        c.fillPath()
        do {
            try Appearance.drawPart("window.title", state: PartState(label: text.text, parameters: ["x": Double(w / 2)]),
                                    in: Art.flipped(CGRect(x: 0, y: 0, width: w, height: h), height: h), context: c)
        } catch { return nil }
        return Art.bitmap(of: c)
    }
}

/// A closed menu on its way out: its nodes (the shadow's pieces and the
/// picture), and the picture's texture, which is ours to destroy.
@safe // holds a texture it destroys itself; the pointer is used only by the compositor's frame clock
final class MenuFade {
    let nodes: [StageNode]
    let texture: UnsafeMutablePointer<wlr_texture>
    let tween: Tween
    init(nodes: [StageNode], texture: UnsafeMutablePointer<wlr_texture>, tween: Tween) {
        self.nodes = nodes; unsafe self.texture = unsafe texture; self.tween = tween
    }
}

/// Exposé, open (or closing).
@safe // its slots hold stage nodes and textures it owns; used only from the compositor's frame clock
final class Expose {
    struct Slot {
        let id: UInt32
        /// Where the window really is (frame included), and where it is drawn.
        let home: Rect
        let rect: Rect
    }
    let display: String
    var slots: [Slot]
    var hovered: UInt32?
    var closing = false
    /// The hovered slot's outline (four fills) and title label.
    var outline: [StageNode] = []
    var label: StageNode?
    var labelTexture: UnsafeMutablePointer<wlr_texture>?

    init(display: String, slots: [Slot]) { self.display = display; self.slots = slots }
}
