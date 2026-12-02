// SPDX-License-Identifier: BSD-2-Clause
//
// Drag and drop carried by Wayland (PHASE4 S5.5): `WaylandClient`'s data
// device and AppKit's dragging (NSDragging.swift), joined. The types and
// their MIME names are `OtoIPC`'s `PasteboardWire`, as the selection's are.

import Foundation
@_spi(Otorongo) import CoreGraphics
@_spi(Otorongo) internal import OtoIPC
import WaylandClient

@MainActor
struct WaylandDragging {
    let clipboard: Clipboard
    let provider: WaylandBackendProvider

    /// One for all the application's connections.
    private static let mark = "\(Clipboard.markPrefix)\(getpid()).\(UInt64.random(in: .min ... .max))"
    /// The connection the drag was last heard of on. Between two, one's
    /// leave may be heard after the other's enter.
    private static weak var over: Clipboard?

    /// Hear of drags over our windows.
    func attach() {
        clipboard.dragMark = Self.mark
        clipboard.onDrag = { [weak clipboard] event in
            // Dispatched where main-actor code runs.
            nonisolated(unsafe) let event = event
            return MainActor.assumeIsolated {
                guard let clipboard else { return .refusal }
                return unsafe Self.hear(event, from: clipboard)
            }
        }
    }

    // MARK: Ours, going out

    func start(_ drag: _CarriedDrag) -> Bool {
        // A window's surface, or a layer's (a desktop's).
        let backend = drag.window._backend as? WaylandWindowBackend
        guard let window: Surface = backend?.surface ?? backend?.layer else { return false }
        var byName: [String: String] = [:]
        var names: [String] = []
        for type in drag.types {
            for name in PasteboardWire.mimeTypes(for: type) where byName[name] == nil {
                byName[name] = type
                names.append(name)
            }
        }
        guard !names.isEmpty else { return false }
        let data = drag.data, ended = drag.ended
        return clipboard.startDrag(
            names, actions: Self.actions(drag.operations), from: window, icon: Self.icon(drag),
            provide: { name in
                MainActor.assumeIsolated { byName[name].flatMap(data).map { Array($0) } }
            },
            ended: { done in MainActor.assumeIsolated { ended(Self.operations(done)) } })
    }

    /// The first item's picture, at most 256 points each way.
    private static func icon(_ drag: _CarriedDrag) -> DragIcon? {
        guard let image = drag.image else { return nil }
        let size = drag.imageSize.width > 0 && drag.imageSize.height > 0 ? drag.imageSize : image.size
        let width = Int(min(max(size.width.rounded(.up), 1), 256))
        let height = Int(min(max(size.height.rounded(.up), 1), 256))
        guard let picture = image.rasterized() else { return nil }
        return DragIcon(width: width, height: height) { buffer in
            guard let context = unsafe CGContext(
                data: buffer.data, width: Int(buffer.width), height: Int(buffer.height), bitsPerComponent: 8,
                bytesPerRow: Int(buffer.stride), space: CGColorSpace(name: CGColorSpace.sRGB)!,
                bitmapInfo: CGImageAlphaInfo.premultipliedFirst.rawValue | CGBitmapInfo.byteOrder32Little.rawValue)
            else { return }
            context.clear(CGRect(x: 0, y: 0, width: width, height: height))
            context.draw(picture, in: CGRect(x: 0, y: 0, width: width, height: height))
        }
    }

    // MARK: Over our windows

    static func actions(_ operations: NSDragOperation) -> DragActions {
        var actions: DragActions = []
        if !operations.isDisjoint(with: [.copy, .link, .generic, .private]) { actions.insert(.copy) }
        if !operations.isDisjoint(with: [.move, .delete]) { actions.insert(.move) }
        return actions
    }

    static func operations(_ actions: DragActions) -> NSDragOperation {
        var operations: NSDragOperation = []
        // A copy is what `.generic` asks for too.
        if actions.contains(.copy) { operations.formUnion([.copy, .generic]) }
        if actions.contains(.move) { operations.insert(.move) }
        return operations
    }

    /// What `operation` is to the window system, with the first type offered.
    private static func answer(_ operation: NSDragOperation, _ types: [String]) -> DragAnswer {
        let wanted = actions(operation)
        guard !wanted.isEmpty, let type = types.first else { return .refusal }
        return DragAnswer(type: type, actions: wanted, preferred: wanted.contains(.copy) ? .copy : .move)
    }

    private static func hear(_ event: DragEvent, from clipboard: Clipboard) -> DragAnswer {
        if event.kind == .enter { over = clipboard }
        if event.kind == .leave {
            guard over === clipboard else { return .refusal }
            over = nil
            _Drag.current?.systemLeft()
            return .refusal
        }
        let drag: _Drag?
        if event.isOwn {
            // With ours over already, what is left of it takes nothing.
            drag = _Drag.current.flatMap { $0.isForeign ? nil : $0 }
        } else if event.kind == .enter {
            let offered = event.types
            drag = _Drag.entered(types: PasteboardWire.types(offering: offered),
                                 allowing: operations(event.sourceActions)) { [weak clipboard] type in
                guard let clipboard, let name = PasteboardWire.mime(for: type, among: offered),
                      let descriptor = clipboard.receiveDragged(name) else { return nil }
                defer { close(descriptor) }
                return Clipboard.readToEnd(descriptor).map { Data($0) }
            }
        } else {
            drag = _Drag.current.flatMap { $0.isForeign ? $0 : nil }
        }
        guard let drag else { return .refusal }
        let window = event.window.flatMap { surface in
            NSApplication.shared.windows.first {
                guard let backend = $0._backend as? WaylandWindowBackend else { return false }
                return (backend.surface ?? backend.layer) === surface
            }
        }
        let point = NSPoint(x: event.x, y: (window?.frame.height ?? 0) - event.y)
        if event.kind == .drop {
            // Moved there first: a drop may come where no motion did.
            _ = drag.systemMoved(to: window, at: point)
            let done = drag.systemDropped()
            return done.isEmpty ? .refusal : answer(done, event.types)
        }
        return answer(drag.systemMoved(to: window, at: point), event.types)
    }
}
