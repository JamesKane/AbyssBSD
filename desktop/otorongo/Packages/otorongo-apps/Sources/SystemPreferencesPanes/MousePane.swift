// SPDX-License-Identifier: BSD-2-Clause
//
// Mouse (PHASE6 S2), laid out from the reference `mouse`: Tracking Speed and
// Double-Click Speed, each a slider of eight ticks, and a box to double-click
// in. The reference shows nothing else (no scrolling speed, no buttons), so
// the pane has nothing else.
//
// The choices are kept under Jaguar's keys (`com.apple.mouse.scaling`, the
// pointer's acceleration, and `com.apple.mouse.doubleClickThreshold`, in
// seconds). The seat reads them when the session starts; the compositor's
// pointer is not changed from here yet.

@_spi(Otorongo) import AppKit
import Foundation
import PrefPaneKit

public enum MouseKeys {
    public static let tracking = "com.apple.mouse.scaling"
    public static let doubleClick = "com.apple.mouse.doubleClickThreshold"
}

public struct MouseModel: Equatable {
    /// Eight ticks, Very Slow to Fast.
    public static let trackingTicks: [Double] = [0, 0.125, 0.5, 0.6875, 1, 1.5, 2, 3]
    /// Eight ticks, Very Slow (a long wait between the clicks) to Fast, in seconds.
    public static let doubleClickTicks: [Double] = [1.5, 1.2, 1.0, 0.8, 0.6, 0.5, 0.4, 0.3]

    public var trackingStep = 3
    public var doubleClickStep = 6

    public init() {}

    public init(_ store: PreferenceStore) {
        trackingStep = Self.nearest(store.double(MouseKeys.tracking, default: Self.trackingTicks[3]), in: Self.trackingTicks)
        doubleClickStep = Self.nearest(store.double(MouseKeys.doubleClick, default: Self.doubleClickTicks[6]), in: Self.doubleClickTicks)
    }

    public func write(to store: PreferenceStore) {
        store.set(Self.trackingTicks[trackingStep], for: MouseKeys.tracking)
        store.set(Self.doubleClickTicks[doubleClickStep], for: MouseKeys.doubleClick)
    }

    /// The index of the tick closest to `value` (an outside program may have written any number).
    static func nearest(_ value: Double, in ticks: [Double]) -> Int {
        ticks.indices.min { abs(ticks[$0] - value) < abs(ticks[$1] - value) } ?? 0
    }
}

/// The box to double-click in: a double-click turns it over, as Jaguar's did to show it was heard.
@MainActor
public final class DoubleClickTestField: NSTextField {
    public private(set) var isHeard = false
    public var onDoubleClick: () -> Void = {}

    /// The rim Jaguar draws round it, measured from `mouse`: the top edge darker, a pale line
    /// along each side with a paler one inside it.
    public override func draw(_ dirtyRect: NSRect) {
        super.draw(dirtyRect)
        let w = bounds.width, h = bounds.height
        // Rectangles are given from the top, whichever way the view is turned.
        func line(_ x: CGFloat, _ y: CGFloat, _ lw: CGFloat, _ lh: CGFloat, _ white: CGFloat) {
            NSColor(calibratedWhite: white / 255, alpha: 1).setFill()
            NSRect(x: x, y: isFlipped ? y : h - y - lh, width: lw, height: lh).fill()
        }
        line(0, 0, w, 1, 190)
        line(1, 1, w - 2, 1, 225)
        for (outer, inner) in [(CGFloat(0), CGFloat(1)), (w - 1, w - 2)] {
            line(outer, 1, 1, h - 1, 225)
            line(inner, 2, 1, h - 3, 248)
        }
    }

    public override func mouseDown(with event: NSEvent) {
        if event.clickCount >= 2 {
            isHeard.toggle()
            backgroundColor = isHeard ? NSColor.selectedTextBackgroundColor : .white
            textColor = isHeard ? .white : .black
            needsDisplay = true
            onDoubleClick()
        }
    }
}

@MainActor
@Responder
public final class MousePane: NSPreferencePane {
    public static let height: CGFloat = 302 - 79
    public private(set) var model: MouseModel
    public let store: PreferenceStore
    public private(set) var trackingSlider: NSSlider?
    public private(set) var doubleClickSlider: NSSlider?
    public private(set) var testField: DoubleClickTestField?

    public init(store: PreferenceStore = PreferenceStore()) {
        self.store = store
        model = MouseModel(store)
        super.init()
    }

    public override func loadMainView() -> NSView {
        let c = PaneCanvas(height: Self.height)
        hardwareHeading(c, "Tracking Speed", [114, 103, 139, 16])
        trackingSlider = Self.slider(c, [114, 137, 139, 25], step: model.trackingStep, target: self, action: "trackingChanged:")
        c.label("Very Slow", [111, 164, 60, 12], size: 10)
        c.label("Fast", [212, 164, 42, 12], size: 10, alignment: .right)

        let rule = NSBox(frame: .zero)
        rule.boxType = .separator
        c.place(rule, [297, 105, 1, 197])

        hardwareHeading(c, "Double-Click Speed", [342, 103, 139, 16])
        doubleClickSlider = Self.slider(c, [342, 137, 139, 25], step: model.doubleClickStep, target: self, action: "doubleClickChanged:")
        c.label("Very Slow", [339, 164, 60, 12], size: 10)
        c.label("Fast", [441, 164, 42, 12], size: 10, alignment: .right)

        let f = DoubleClickTestField(frame: .zero)
        f.stringValue = "Double-click here to test"
        f.font = NSFont.systemFont(ofSize: 13)
        f.isEditable = false
        f.isSelectable = false
        f.isBezeled = false
        f.drawsBackground = true
        f.backgroundColor = .white
        c.place(f, [328, 203, 175, 24])
        testField = f
        return c
    }

    private static func slider(_ c: PaneCanvas, _ r: [CGFloat], step: Int, target: AnyObject, action: String) -> NSSlider {
        let s = NSSlider(value: Double(step), minValue: 0, maxValue: 7, target: target, action: Selector(action))
        s.numberOfTickMarks = 8
        s.allowsTickMarkValuesOnly = true
        hardwareGraduate(s, length: r[2])
        return c.place(s, r)
    }

    func save() { model.write(to: store) }

    @IBAction public func trackingChanged(_ sender: Any?) {
        guard let s = sender as? NSSlider else { return }
        model.trackingStep = min(max(Int(s.doubleValue.rounded()), 0), MouseModel.trackingTicks.count - 1)
        save()
    }

    @IBAction public func doubleClickChanged(_ sender: Any?) {
        guard let s = sender as? NSSlider else { return }
        model.doubleClickStep = min(max(Int(s.doubleValue.rounded()), 0), MouseModel.doubleClickTicks.count - 1)
        save()
    }
}
