// SPDX-License-Identifier: BSD-2-Clause
//
// The banner's window and what it does with what the bridge says (PHASE4
// S7.N): a layer surface at the top right, under the menu bar, that never
// takes the keyboard and takes the pointer on the cards only. The bridge
// owns every notification's life (its clock, its signals); this shows what it
// is told, and says what the person did. It stays hidden while there is
// nothing to show.

@_spi(Otorongo) import AppKit
import WaylandClient
@_spi(Otorongo) import OtoIPC

@MainActor
package final class Banner {
    package let window: NSWindow
    package let view: BannerView
    package let model: BannerModel
    /// What the person did, for the bridge.
    package var onReport: (NotificationWire.Report) -> Void = { _ in }
    /// A line for the log: what shows, what goes, what was done.
    package var trace: ((String) -> Void)?

    package init() {
        let model = BannerModel(measure: BannerView.measure)
        self.model = model
        let side = NSRect(x: 0, y: 0, width: BannerMetrics.cardWidth + 2 * BannerMetrics.margin, height: 1)
        window = NSWindow(contentRect: side, styleMask: [], backing: .buffered, defer: false)
        window.backgroundColor = .clear
        // Under the menu bar's own zone (no exclusive zone of its own), above windows,
        // never the keyboard's.
        window._layerPlacement = LayerPlacement(level: .top, edges: [.top, .right], exclusiveZone: 0,
                                                keyboard: .never, name: "notifications")
        view = BannerView(model: model, frame: side)
        view.autoresizingMask = [.width, .height]
        window.contentView = view
        view.onActivate = { [weak self] hit in self?.activate(hit) }
    }

    /// One message from the bridge; false when it makes no sense.
    @discardableResult
    package func handle(_ message: Msg) -> Bool {
        if let post = NotificationWire.post(message) {
            show(post)
        } else if let id = NotificationWire.closed(message) {
            remove(id, said: "close")
        } else {
            return false
        }
        return true
    }

    package func show(_ post: NotificationWire.Post) {
        model.post(post)
        trace?("show \(post.id) \(post.summary)\(post.actions.isEmpty ? "" : " [" + post.actions.map(\.key).joined(separator: ",") + "]")")
        refresh()
    }

    private func remove(_ id: UInt32, said: String) {
        guard model.remove(id) else { return }
        trace?("\(said) \(id)")
        refresh()
    }

    /// The person clicked: on a button, which says so and waits to be told
    /// whether the notification stays (a resident one does); on the card,
    /// which dismisses it.
    package func activate(_ hit: BannerModel.Hit) {
        switch hit {
        case .button(let id, let key):
            trace?("invoked \(id) \(key)")
            onReport(.invoked(id: id, action: key))
        case .card(let id):
            trace?("dismissed \(id)")
            model.remove(id)
            refresh()
            onReport(.dismissed(id: id))
        }
    }

    /// The window's size and input follow the stack; with none, it goes.
    private func refresh() {
        let size = model.surfaceSize
        trace?("stack \(model.count) shown \(model.placed.count) waiting \(model.waiting)")
        guard size != .zero else {
            window.orderOut(nil)
            return
        }
        if window.frame.size != NSSize(width: size.width, height: size.height) {
            window.setContentSize(NSSize(width: size.width, height: size.height))
        }
        // The pointer is taken on the cards only (the view runs down; the
        // window's own coordinates run up).
        let rects = model.inputRects
        if let top = rects.map(\.minY).min(), let bottom = rects.map(\.maxY).max(),
           let left = rects.map(\.minX).min(), let right = rects.map(\.maxX).max() {
            window._layerInputRect = NSRect(x: left, y: size.height - bottom, width: right - left, height: bottom - top)
        }
        view.needsDisplay = true
        window.orderFront(nil)
    }
}
