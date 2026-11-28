// SPDX-License-Identifier: BSD-2-Clause
//
// AppKit's control goldens (PHASE3 P3.10): each control, drawn by AppKit
// alone, frozen once its live reference check passed
// (refcheck/scenes.md, "Live AppKit windows"). They lock what passed;
// ControlTests prove the same renders equal the Phase 1 parts.
//
// `OTO_GOLDEN_UPDATE=appkit swift test` rewrites them (CLAUDE.md: one
// group at a time, only after the checks pass).

import Foundation
import Testing
@testable @_spi(Otorongo) import AppKit

struct ControlGolden: CustomStringConvertible, Sendable {
    let name: String
    let make: @MainActor @Sendable () -> NSView
    var description: String { name }

    static let all: [ControlGolden] = [
        .init(name: "button") { NSButton(title: "Screen Effects…", target: nil, action: nil).framed(120, 23) },
        .init(name: "button-default") {
            let b = NSButton(title: "OK", target: nil, action: nil); b.keyEquivalent = "\r"; return b.framed(94, 23)
        },
        .init(name: "button-pressed") {
            let b = NSButton(title: "Cancel", target: nil, action: nil); b.highlight(true); return b.framed(82, 23)
        },
        .init(name: "button-disabled") {
            let b = NSButton(title: "Open", target: nil, action: nil); b.isEnabled = false; return b.framed(74, 23)
        },
        .init(name: "checkbox-off") { NSButton(checkboxWithTitle: "", target: nil, action: nil).framed(18, 18) },
        .init(name: "checkbox-on") {
            let b = NSButton(checkboxWithTitle: "", target: nil, action: nil); b.state = .on; return b.framed(18, 18)
        },
        .init(name: "radio-off") { NSButton(radioButtonWithTitle: "", target: nil, action: nil).framed(18, 17) },
        .init(name: "radio-on") {
            let b = NSButton(radioButtonWithTitle: "", target: nil, action: nil); b.state = .on; return b.framed(18, 17)
        },
        .init(name: "textfield") { let t = NSTextField(frame: .zero); t.stringValue = "12"; return t.framed(45, 23) },
        .init(name: "slider-ticks") {
            let s = NSSlider(value: 0.2, minValue: 0, maxValue: 1, target: nil, action: nil)
            s.numberOfTickMarks = 16
            return s.framed(347, 25)
        },
        .init(name: "separator") { let b = NSBox(frame: .zero); b.boxType = .separator; return b.framed(120, 1) },
    ]
}

extension NSView {
    @MainActor func framed(_ w: CGFloat, _ h: CGFloat) -> NSView {
        frame = NSRect(x: 0, y: 0, width: w, height: h)
        return self
    }
}

let goldensDir = URL(fileURLWithPath: #filePath).deletingLastPathComponent()
    .appendingPathComponent("Goldens/appkit")

@MainActor @Suite struct ControlGoldenTests {
    @Test(arguments: ControlGolden.all)
    func controlMatchesItsGolden(_ g: ControlGolden) throws {
        let image = render(g.make())
        let file = goldensDir.appendingPathComponent("\(g.name).png")
        if ProcessInfo.processInfo.environment["OTO_GOLDEN_UPDATE"] == "appkit" {
            try FileManager.default.createDirectory(at: goldensDir, withIntermediateDirectories: true)
            try #require(image.pngData()).write(to: file)
            return
        }
        let golden = try #require(CGImage.decodePNG(try Data(contentsOf: file)), "missing golden \(g.name).png")
        #expect(inked(image), "\(g.name) drew nothing")
        // One level: rasterizer rounding may differ between hosts.
        #expect(worst(image, golden) <= 1, "\(g.name) differs from its golden")
    }
}
