// SPDX-License-Identifier: BSD-2-Clause
//
// The lock screen's picture (PHASE6 S3): the desktop dimmed, and a panel of
// Aqua's pinstripe with our mark, the person's name and a field that shows
// dots. Composed: no Jaguar reference shows a lock (REFERENCE-SCREENS §5).
// Drawn with y up, as CoreGraphics does.

@_spi(Otorongo) import Appearance
@_spi(Otorongo) import CoreGraphics
@_spi(Otorongo) import OtoText
import Foundation

public enum LockPainter {
    public static let panelSize = CGSize(width: 340, height: 170)

    public static func draw(_ model: LockModel, userName: String, in c: CGContext, size: CGSize) {
        c.setFillColor(CGColor(red: 0.07, green: 0.12, blue: 0.22, alpha: 1))
        c.fill(CGRect(origin: .zero, size: size))
        // A shake after a refusal: a few points each way, by the count.
        let shake: CGFloat = model.refusals > 0 && model.state != .waiting ? (model.refusals % 2 == 0 ? 6 : -6) : 0
        let p = CGRect(x: ((size.width - panelSize.width) / 2).rounded() + shake, y: ((size.height - panelSize.height) / 2).rounded(),
                       width: panelSize.width, height: panelSize.height)
        try? Appearance.drawPart("pinstripe", in: p, context: c)
        c.setStrokeColor(CGColor(gray: 0.3, alpha: 1))
        c.stroke(p.insetBy(dx: 0.5, dy: 0.5))
        if let mark = Appearance.mark(points: 48) {
            c.draw(mark, in: CGRect(x: p.minX + 20, y: p.maxY - 20 - 48, width: 48, height: 48))
        }
        let ink = CGColor(gray: 0, alpha: 1)
        let grey = CGColor(gray: 0.35, alpha: 1)
        func text(_ s: String, _ x: CGFloat, _ y: CGFloat, size pt: CGFloat, bold: Bool = false, color: CGColor) {
            let run = Shaper.shape(s, size: pt, fonts: Appearance.fonts(.chrome, bold: bold))
            c.setFillColor(color)
            c.draw(run, at: CGPoint(x: x, y: y))
        }
        text(userName, p.minX + 82, p.maxY - 42, size: 15, bold: true, color: ink)
        text("Enter your password to unlock the screen.", p.minX + 82, p.maxY - 62, size: 11, color: grey)
        // The field: a white well with dots.
        let field = CGRect(x: p.minX + 20, y: p.minY + 58, width: p.width - 40, height: 24)
        c.setFillColor(CGColor(gray: 1, alpha: 1)); c.fill(field)
        c.setStrokeColor(CGColor(gray: 0.45, alpha: 1)); c.stroke(field.insetBy(dx: 0.5, dy: 0.5))
        c.setFillColor(ink)
        for i in 0 ..< min(model.dots, 28) {
            c.fillEllipse(in: CGRect(x: field.minX + 8 + CGFloat(i) * 10, y: field.midY - 3, width: 6, height: 6))
        }
        switch model.state {
        case .checking: text("Checking\u{2026}", p.minX + 20, p.minY + 30, size: 11, color: grey)
        case .refused(let why): text(why, p.minX + 20, p.minY + 30, size: 11, color: CGColor(red: 0.7, green: 0, blue: 0, alpha: 1))
        default: break
        }
    }
}
