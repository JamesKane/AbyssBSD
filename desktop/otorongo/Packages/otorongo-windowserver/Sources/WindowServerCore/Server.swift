// SPDX-License-Identifier: BSD-2-Clause
//
// The WindowServer, put together: the wlroots session, one frame clock and
// scene per output (earliest deadline first, `Conductor`), the stage the
// compositor feeds, the compositor and the seat. `run` and `headless` with
// a socket are this; the bench modes are Bench.swift.
//
// Single-threaded: clients are serviced inside the frame clock's wait, only
// in the slack before a deadline (ADE PHASE6 P6.5).

@_spi(Otorongo) import CoreGraphics
import CWlroots
import Foundation

#if canImport(Glibc)
import Glibc
#endif

@safe // owns its stop flag and signal sources, freed in deinit; pointers are private
package final class Server {
    package let session: WlrootsSession
    package let stage = Stage()
    package let compositor: Compositor
    package let seat: Seat
    package private(set) var outputs: [WlrootsOutput] = []
    package private(set) var scenes: [SurfaceScene] = []
    private var conductor: Conductor<WlrootsOutput, SurfaceScene>?
    private var recorders: [FlightRecorder] = []
    /// Outputs whose rate may have changed since the last frame: retuned
    /// after the frame, never inside an event dispatch (ADE §2.114).
    private var retunes: Set<Int> = []
    /// A new output arrived while a frame was being served: the conductor
    /// is rebuilt after it.
    private var rebuildPending = false
    private var serving = false
    /// Set by `stop()` or a SIGTERM/SIGINT/SIGHUP. Heap-allocated, so the
    /// signal sources can point at it before the server is fully made.
    private let stopFlag: UnsafeMutablePointer<Bool>
    private var stopRequested: Bool {
        get { unsafe stopFlag.pointee }
        set { unsafe stopFlag.pointee = newValue }
    }
    private var signalSources: [OpaquePointer?] = unsafe []
    package private(set) var framesServed = 0

    /// - Parameters:
    ///   - socket: the ordinary Wayland socket (a path, or a name in
    ///     `XDG_RUNTIME_DIR`); nil takes the first free `wayland-N`.
    ///   - privilegedSocket: the shell's socket (P2.8; for now ordinary).
    package init(_ kind: WlrootsSession.Kind, socket: String?, privilegedSocket: String? = nil,
                 places: PlaceStore = MemoryPlaces(), keyboardDefaults: UserDefaults? = nil,
                 xwayland: Bool = false, xwaylandDisplayFile: String? = nil, verbose: Bool = false) throws {
        session = try WlrootsSession(kind, verbose: verbose)
        // Signals first, before any socket exists: once loginwindow can
        // connect, it can also send SIGTERM, and that must end the loop
        // cleanly, never kill the process with its sockets left behind.
        let flag = UnsafeMutablePointer<Bool>.allocate(capacity: 1)
        unsafe flag.initialize(to: false)
        unsafe stopFlag = unsafe flag
        for sig in [SIGTERM, SIGINT, SIGHUP] {
            unsafe signalSources.append(wl_event_loop_add_signal(session.eventLoop, sig, { _, data in
                unsafe data?.assumingMemoryBound(to: Bool.self).pointee = true
                return 0
            }, unsafe flag))
        }
        // The outputs side by side, the first the main display.
        var displays: [DisplayBox] = []
        var x: Int32 = 0
        for unsafe o in unsafe session.outputs {
            let name = unsafe String(cString: o.pointee.name)
            unsafe displays.append(DisplayBox(name: name, x: x, y: 0, width: o.pointee.width, height: o.pointee.height,
                                       scale: Double(o.pointee.scale)))
            unsafe x += o.pointee.width
        }
        let layout = DisplayLayout(displays)
        compositor = try Compositor(session: session, layout: layout, stage: stage, places: places,
                                    socket: socket, privilegedSocket: privilegedSocket, xwayland: xwayland)
        compositor.xwaylandDisplayFile = xwaylandDisplayFile
        seat = try Seat(compositor: compositor, keyboardDefaults: keyboardDefaults)
        for unsafe (o, d) in unsafe zip(session.outputs, displays) { unsafe addOutput(o, display: d) }
        rebuildConductor()

        unsafe session.onOutputRemoved = { [unowned self] o in unsafe outputLeft(o) }
        unsafe session.onOutputAdded = { [unowned self] o in unsafe outputArrived(o) }
        session.onSessionActive = { [unowned self] active in sessionActive(active) }
    }

    deinit {
        for unsafe s in unsafe signalSources { if let s = unsafe s { unsafe wl_event_source_remove(s) } }
        unsafe stopFlag.deallocate()
    }

    private func addOutput(_ o: UnsafeMutablePointer<wlr_output>, display d: DisplayBox) {
        let out = unsafe WlrootsOutput(o, session: session)
        let scene = SurfaceScene(display: d, capacity: 2048, nodeCapacity: 1024)
        unsafe scene.renderer = unsafe session.renderer
        out.scene = scene
        // A display that appears while the session is locked shows the lock
        // band and nothing else, never the desktop.
        scene.locked = compositor.locked
        outputs.append(out)
        scenes.append(scene)
        recorders.append(FlightRecorder(capacity: 1024))
        stage.adopt(scene)
    }

    private func rebuildConductor() {
        guard !outputs.isEmpty else { conductor = nil; return }
        conductor = Conductor(outputs: outputs, sinks: scenes)
    }

    // MARK: - Outputs that go and come back (ADE HANDOFF §2.114)

    /// Displays removed from the layout because their output went and the
    /// seat was ours (a monitor unplugged), by name: the box and its place in
    /// the order, for the same name to come back to.
    package private(set) var absent: [String: (box: DisplayBox, index: Int)] = [:]
    /// Displays whose output went with the seat (a VT switch). They keep
    /// their place in the layout, with their windows, until the seat is back
    /// and the outputs it announces have been matched to them.
    package private(set) var parkedForPause: Set<String> = []
    /// Outputs announced after a pause that name no display yet: matched
    /// when the seat is back and all of them are known.
    private var pendingArrivals: [UnsafeMutablePointer<wlr_output>] = unsafe []

    /// Inside wlroots' destroy signal for `o`: every holder lets go of it.
    private func outputLeft(_ o: UnsafeMutablePointer<wlr_output>) {
        unsafe pendingArrivals.removeAll { $0 == o }
        compositor.outputLost(o)
        for out in outputs where unsafe out.isBound(to: o) {
            out.detach()
            if session.paused {
                parkedForPause.insert(out.name)
            } else {
                unplug(out.name)
            }
        }
    }

    /// A display's output is gone and the seat is ours: it is a monitor
    /// unplugged. Its windows move; the same name may come back.
    private func unplug(_ name: String) {
        if let gone = compositor.removeDisplay(name) {
            absent[name] = gone
        } else {
            ServerLog.say("display \(name) is gone, the last one: kept, waiting for it to return")
        }
    }

    /// An output came (back): the same name reattaches, keeping its scene
    /// and clock; one that names no display takes the place of the only one
    /// waiting (a connector renumbered, a monitor swapped), else joins the
    /// layout to the right.
    private func outputArrived(_ o: UnsafeMutablePointer<wlr_output>) {
        let name = unsafe String(cString: o.pointee.name)
        announcedSincePause += 1
        if let i = outputs.firstIndex(where: { $0.name == name && !$0.attached }) {
            reattach(i, o)
            return
        }
        // After a pause the outputs come first and the seat's own signal
        // after: wait for all of them before deciding which is which.
        if !parkedForPause.isEmpty {
            unsafe pendingArrivals.append(o)
            return
        }
        newOutput(o, waiting: waitingOutputs())
    }

    /// Displays still in the layout whose output is not there.
    private func waitingOutputs() -> [Int] {
        outputs.indices.filter { !outputs[$0].attached && absent[outputs[$0].name] == nil }
    }

    /// An output no display of that name waits for: the only waiting one is
    /// the same display under another name; otherwise it is a new display.
    private func newOutput(_ o: UnsafeMutablePointer<wlr_output>, waiting: [Int]) {
        let name = unsafe String(cString: o.pointee.name)
        if waiting.count == 1, outputs.count > 0 {
            let i = waiting[0]
            let old = outputs[i].name
            ServerLog.say("output \(name) takes the place of \(old)")
            outputs[i].rename(to: name)
            parkedForPause.remove(old)
            compositor.renameDisplay(from: old, to: name)
            reattach(i, o)
            return
        }
        var layout = compositor.layout
        let b = layout.bounds
        let d = unsafe DisplayBox(name: name, x: b.x + b.width, y: 0, width: o.pointee.width, height: o.pointee.height,
                           scale: Double(o.pointee.scale))
        layout.add(d)
        unsafe addOutput(o, display: d)
        if serving { rebuildPending = true } else { rebuildConductor() }
        compositor.outputsChanged(layout)
        compositor.outputReturned(o)
        compositor.arrangeLayers()
    }

    /// Output `i` has a `wlr_output` again.
    private func reattach(_ i: Int, _ o: UnsafeMutablePointer<wlr_output>) {
        let name = outputs[i].name
        unsafe outputs[i].attach(o)
        retunes.insert(i)
        parkedForPause.remove(name)
        compositor.outputReturned(o)
        if let gone = absent.removeValue(forKey: name) {
            compositor.restoreDisplay(gone.box, at: gone.index)
        } else {
            // wlroots dropped the old output from its layout and from the
            // surfaces' enter lists, and the new one has no head published.
            compositor.outputsChanged(compositor.layout)
            compositor.arrangeLayers()
        }
        ServerLog.say("output \(name) is attached")
    }

    /// Outputs announced since the seat went away: evidence that the backend
    /// announces before it says the seat is back (DRM does), so what is still
    /// missing then did not come back.
    private var announcedSincePause = 0
    /// Frames left before displays still waiting after a resume are given up:
    /// zero when nothing waits. A backend that announced its outputs *after*
    /// the seat's signal (nothing announced when it came) gets this long.
    private var settleFramesLeft = 0
    package static let settleGraceFrames = 30

    /// The seat went away or came back (`WlrootsSession.onSessionActive`).
    private func sessionActive(_ active: Bool) {
        guard active else {
            announcedSincePause = 0
            settleFramesLeft = 0
            compositor.sessionPaused()
            return
        }
        if announcedSincePause > 0 || parkedForPause.isEmpty {
            settle()
        } else {
            // Nothing has been announced: either none returned or the
            // announcements are still to come. Waiting costs a few frames;
            // giving up too early moves windows and closes layer surfaces,
            // which cannot be undone.
            settleFramesLeft = Self.settleGraceFrames
            ServerLog.say("session: the seat is back and no output announced yet; waiting \(settleFramesLeft) frames")
        }
        for s in scenes { s.invalidate() }
        compositor.sessionResumed()
    }

    /// Decide what the outputs announced after a pause were. A single display
    /// waiting and a single output unmatched are the same display under
    /// another name. Displays still waiting did not come back.
    private func settle() {
        settleFramesLeft = 0
        let arrivals = unsafe pendingArrivals
        unsafe pendingArrivals = unsafe []
        var waiting = waitingOutputs().filter { parkedForPause.contains(outputs[$0].name) }
        if arrivals.count == 1, waiting.count == 1 {
            unsafe newOutput(arrivals[0], waiting: waiting)
            waiting = []
        } else {
            for unsafe o in unsafe arrivals { newOutput(o, waiting: []) }
        }
        let gone = waiting.map { outputs[$0].name }
        parkedForPause = []
        for name in gone { unplug(name) }
    }

    private func tickSettle() {
        guard settleFramesLeft > 0 else { return }
        settleFramesLeft -= 1
        if settleFramesLeft == 0 { settle() }
    }

    /// The main display's input-to-reply samples (C6).
    package var replyLatency: InputLatencies { replies(.menu) }

    package func replies(_ kind: ReplyKind) -> InputLatencies {
        guard let m = conductor?.metronomes.first else { return InputLatencies() }
        return switch kind {
        case .menu: m.replyLatency
        case .switching: m.switchLatency
        case .pointer: m.pointerLatency
        }
    }

    /// Serve the next frame (whichever output is due first), then release
    /// clients to draw the one after.
    package func frame() {
        if session.rendererLost { replaceRenderer() }
        guard var c = conductor else {
            session.dispatch(timeoutMs: 16)
            tickSettle()
            return
        }
        conductor = nil
        serving = true
        c.serveNext(recorders: recorders)
        serving = false
        if rebuildPending {
            rebuildPending = false
            rebuildConductor()
        } else {
            for i in retunes where i < outputs.count {
                outputs[i].refreshPeriod()
                c.retune(i, periodHintNs: outputs[i].periodHintNs)
            }
            conductor = c
        }
        retunes = []
        compositor.endFrame()
        framesServed += 1
        tickSettle()
    }

    /// Frames to let pass before trying again, after no renderer could be made.
    private var rendererRetryIn = 0

    /// The GPU was reset. Clients that draw with it lose their own contexts
    /// and see to that themselves; the rest are drawn again from the buffers
    /// they last gave.
    private func replaceRenderer() {
        guard rendererRetryIn == 0 else { rendererRetryIn -= 1; return }
        let replaced = session.replaceRenderer { compositor.dropTextures() }
        guard replaced else {
            ServerLog.say("the GPU was reset and no new renderer could be made; trying again")
            rendererRetryIn = 30
            return
        }
        unsafe compositor.art.renderer = unsafe session.renderer
        for o in outputs { o.rendererReplaced() }
        compositor.redrawArt()
        ServerLog.say("the GPU was reset: drawing with a new renderer (\(session.rendererName))")
    }

    /// Frames until `stop()` or a SIGTERM/SIGINT/SIGHUP.
    package func run() {
        while !stopRequested { frame() }
    }

    package func stop() { stopRequested = true }

    /// Before the server is released: disconnect every client while the
    /// compositor's objects still exist (wlroots expects clients gone before
    /// its globals), and stop listening for signals. Releasing the server
    /// then destroys the privileged socket and the display, which removes
    /// the sockets and the lock file.
    package func shutdown() {
        compositor.stopXWayland()
        for unsafe s in unsafe signalSources { if let s = unsafe s { unsafe wl_event_source_remove(s) } }
        unsafe signalSources = unsafe []
        unsafe wl_display_destroy_clients(session.display)
    }

    private var measureFrom: [UInt64] = []
    private var commitsFrom = 0
    private var framesFrom = 0
    private var repliesFrom: [ReplyKind: Int] = [:]

    /// C6's lines for one kind of reply (`name`): those since measuring
    /// began, the 99th percentile (nearest rank) and the median and worst, in
    /// frames and milliseconds.
    private func replyReport(_ kind: ReplyKind, _ name: String) -> [String] {
        let all = replies(kind)
        let n = min(all.count - repliesFrom[kind, default: 0], all.retained)
        func line(_ what: String, _ value: String) -> String {
            let title = "\(name) \(what)"
            return title + String(repeating: " ", count: max(1, 18 - title.count)) + value
        }
        var lines = [line("replies", "\(n)")]
        guard n > 0 else { return lines }
        let samples = (all.retained - n..<all.retained).map { all.sample($0) }
        func rank(_ p: Int) -> Int { min(max(1, (p * n + 99) / 100), n) - 1 }
        let frames = samples.map(\.frames).sorted(), ns = samples.map(\.ns).sorted()
        func ms(_ v: UInt64) -> String { "\(v / 1_000_000).\(String(v % 1_000_000 / 10_000 + 100).dropFirst())" }
        lines.append(line("reply p99", "\(frames[rank(99)]) frames"))
        lines.append(line("reply p99 ms", "\(ms(ns[rank(99)]))"))
        lines.append(line("reply median", "\(ms(ns[rank(50)])) ms, best \(ms(ns[0])) ms, worst \(ms(ns[n - 1])) ms"))
        return lines
    }

    /// Start the measured part of a run: `report` counts from here. Before
    /// it, the latch margin is still learning the display and clients are
    /// still connecting (the warm-up).
    package func beginMeasurement() {
        measureFrom = recorders.map(\.count)
        commitsFrom = compositor.clientCommits
        framesFrom = framesServed
        for kind in [ReplyKind.menu, .switching, .pointer] { repliesFrom[kind] = replies(kind).count }
    }

    /// The main display's frames since `beginMeasurement`: how many, how many
    /// missed their flip, and the p50 and p99 of what compositing them cost
    /// (ns). For the effect benches (`oto-effectbench`), which print them as
    /// the C1 benches do. Off the frame path: it sorts a copy.
    package func measuredFrames() -> (frames: Int, missed: Int, costP50Ns: UInt64, costP99Ns: UInt64) {
        guard let r = recorders.first else { return (0, 0, 0, 0) }
        let from = measureFrom.first ?? 0
        let n = min(Int(r.count &- from), r.retained)
        var costs: [UInt64] = []
        costs.reserveCapacity(n)
        var missed = 0
        for i in (r.retained - n)..<r.retained {
            let f = r.retainedRecord(i)
            costs.append(f.costNs)
            if f.missed { missed += 1 }
        }
        costs.sort()
        func at(_ p: Double) -> UInt64 { costs.isEmpty ? 0 : costs[Int((p / 100 * Double(costs.count - 1)).rounded())] }
        return (n, missed, at(50), at(99))
    }

    /// The run's summary, for `headless --socket --frames` and the C2 bench:
    /// missed flips over every output's frames since `beginMeasurement` (or
    /// the start), the commits clients made in that time, and the main
    /// display's period.
    package func report() -> [String] {
        var missed = 0, frames = 0
        for (i, r) in recorders.enumerated() {
            let s = r.since(i < measureFrom.count ? measureFrom[i] : 0)
            missed += s.missed; frames += s.frames
        }
        let period = outputs.first?.periodHintNs ?? 0
        return [
            "frames measured   \(framesServed - framesFrom) (of \(framesServed) served)",
            "missed flips      \(missed) of \(frames)",
            "client commits    \(compositor.clientCommits - commitsFrom)",
            "display period    \(period) ns",
        ] + replyReport(.menu, "menu") + replyReport(.switching, "switch") + replyReport(.pointer, "pointer")
    }

    /// Ask for real-time scheduling, as the frame contract wants on metal.
    /// Refused without the privilege, which is said and not fatal.
    @discardableResult
    package static func requestRealtime() -> Bool {
        let e = tw_request_realtime(16)
        if e != 0 { ServerLog.say(unsafe "real-time priority refused (\(String(cString: strerror(e)))); running without it") }
        return e == 0
    }
}
