// SPDX-License-Identifier: BSD-2-Clause
//
// The conformances RefCheckCore draws through: parts from Appearance, text
// from OtoText with the theme's fonts.

@_spi(Otorongo) import CoreGraphics
@_spi(Otorongo) import Appearance
@_spi(Otorongo) import OtoText
import RefCheckCore

struct AppearanceRenderer: PartRendering {
    func draw(part: String, spec: PartSpec, size: String, in rect: CGRect, context: CGContext) throws {
        guard let controlSize = ControlSize(rawValue: size) else {
            throw RefCheckError.usage("size \(size) is not \(ControlSize.allCases.map(\.rawValue).joined(separator: ", "))")
        }
        try Appearance.drawPart(part, state: PartState(try DrawState(names: spec.states), size: controlSize,
                                                       label: spec.label, parameters: spec.parameters),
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
