// SPDX-License-Identifier: BSD-2-Clause
//
// The conformances RefCheckCore draws through: parts from Appearance, text
// from OtoText with the theme's fonts.

@_spi(Otorongo) import CoreGraphics
@_spi(Otorongo) import Appearance
@_spi(Otorongo) import OtoText
import RefCheckCore

struct AppearanceRenderer: PartRendering {
    func draw(part: String, state: Set<String>, size: String, in rect: CGRect, context: CGContext) throws {
        // Parameters ride in the state as name=value (e.g. "r=7", "value=0.4").
        var flags = Set<String>(), params: [String: Double] = [:], label = ""
        for s in state {
            if s.hasPrefix("label=") { label = String(s.dropFirst(6)); continue }
            let kv = s.split(separator: "=", maxSplits: 1)
            if kv.count == 2, let v = Double(kv[1]) { params[String(kv[0])] = v } else { flags.insert(s) }
        }
        try Appearance.drawPart(part, state: PartState(flags, size: ControlSize(rawValue: size) ?? .regular,
                                                       label: label, parameters: params),
                                in: rect, context: context)
    }
    func partNames() -> [String] { Appearance.partNames() }
}

struct OtoTextRenderer: RefCheckCore.TextRendering {
    func draw(text: String, role: String, size: CGFloat, baseline: CGPoint, color: CGColor, context: CGContext) throws {
        let bold = role.hasSuffix(".bold")
        let r = TextRole(rawValue: bold ? String(role.dropLast(5)) : role) ?? .interface
        let run = Shaper.shape(text, size: size, fonts: Appearance.fonts(r, bold: bold))
        context.saveGState()
        context.setFillColor(color)
        context.draw(run, at: baseline)
        context.restoreGState()
    }
}
