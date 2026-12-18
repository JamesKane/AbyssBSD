// SPDX-License-Identifier: BSD-2-Clause
//
// The login window's picture (PHASE6 S3), laid out from the references
// `login-1` (the list), `login-2` (the password) and `login-3` (logging in):
// a 480-wide flat panel of Aqua's pinstripe, 340 high on the list and 352 on
// the other two, with the product's name over the computer's, the person's
// picture and name, and round glass buttons with their captions below.
//
// Rectangles are in the panel's own pixels, origin at its top left.

@_spi(Otorongo) import AppKit
@_spi(Otorongo) import Appearance
import Foundation

/// The panel's pinstripe, from the theme.
@MainActor
final class PinstripeView: NSView {
    override var isFlipped: Bool { true }
    override func draw(_ dirtyRect: NSRect) {
        guard let c = NSGraphicsContext.current?.cgContext else { return }
        try? Appearance.drawPart("pinstripe", in: CGRect(origin: .zero, size: bounds.size), context: c)
    }
}

/// The product's mark, from the theme.
@MainActor
final class MarkView: NSView {
    override var isFlipped: Bool { true }
    override func draw(_ dirtyRect: NSRect) {
        guard let c = NSGraphicsContext.current?.cgContext, let m = Appearance.mark(points: bounds.height) else { return }
        // The context here is flipped like the view; draw the picture upright.
        c.saveGState()
        c.translateBy(x: 0, y: bounds.height); c.scaleBy(x: 1, y: -1)
        c.draw(m, in: CGRect(origin: .zero, size: bounds.size))
        c.restoreGState()
    }
}

/// A round glass button with a glyph in it (Restart, Shut Down, Go Back, Log In) and its caption beneath.
@MainActor
public final class RoundGlyphButton: NSView {
    public enum Glyph { case restart, shutDown, goBack, logIn }
    public let glyph: Glyph
    public var onClick: () -> Void = {}
    public override var isFlipped: Bool { true }
    private var pressed = false

    public init(_ glyph: Glyph, caption: String, frame: NSRect) {
        self.glyph = glyph
        super.init(frame: frame)
        let t = NSTextField(labelWithString: caption)
        t.font = NSFont.systemFont(ofSize: 11)
        t.alignment = .center
        t.frame = NSRect(x: 0, y: 30, width: frame.width, height: 15)
        addSubview(t)
    }
    public required init?(coder: NSCoder) { nil }

    public override func acceptsFirstMouse(for event: NSEvent?) -> Bool { true }
    public override func mouseDown(with event: NSEvent) { pressed = true; needsDisplay = true }
    public override func mouseUp(with event: NSEvent) {
        let inside = bounds.contains(convert(event.locationInWindow, from: nil))
        pressed = false; needsDisplay = true
        if inside { onClick() }
    }

    public override func draw(_ dirtyRect: NSRect) {
        guard let c = NSGraphicsContext.current?.cgContext else { return }
        let d: CGFloat = 30
        let disc = CGRect(x: (bounds.width - d) / 2, y: 0, width: d, height: d)
        let blue = glyph == .logIn
        // A glass disc: a vertical gradient with a rim, lighter when it is the default button.
        let space = CGColorSpaceCreateDeviceRGB()
        let top: [CGFloat] = blue ? [0.45, 0.70, 0.95, 1] : [0.97, 0.97, 0.97, 1]
        let bottom: [CGFloat] = blue ? [0.10, 0.35, 0.80, 1] : [0.62, 0.62, 0.64, 1]
        c.saveGState()
        c.addEllipse(in: disc)
        c.clip()
        if let g = unsafe CGGradient(colorSpace: space, colorComponents: top + bottom, locations: [0, 1], count: 2) {
            c.drawLinearGradient(g, start: CGPoint(x: 0, y: disc.minY), end: CGPoint(x: 0, y: disc.maxY), options: [])
        }
        c.restoreGState()
        c.setStrokeColor(CGColor(red: 0.30, green: 0.30, blue: 0.32, alpha: 1))
        c.setLineWidth(1)
        c.strokeEllipse(in: disc.insetBy(dx: 0.5, dy: 0.5))
        if pressed { c.setFillColor(CGColor(gray: 0, alpha: 0.2)); c.fillEllipse(in: disc) }
        // The glyph, in ink.
        let ink = blue ? CGColor(gray: 0.05, alpha: 1) : CGColor(gray: 0.12, alpha: 1)
        c.setStrokeColor(ink)
        c.setFillColor(ink)
        c.setLineWidth(1.6)
        let m = CGPoint(x: disc.midX, y: disc.midY)
        switch glyph {
        case .restart:
            c.move(to: CGPoint(x: m.x + 5, y: m.y - 7)); c.addLine(to: CGPoint(x: m.x - 6, y: m.y))
            c.addLine(to: CGPoint(x: m.x + 5, y: m.y + 7)); c.closePath(); c.strokePath()
        case .shutDown:
            c.addArc(center: m, radius: 6, startAngle: -.pi / 2 + 0.6, endAngle: -.pi / 2 - 0.6 + 2 * .pi, clockwise: false)
            c.strokePath()
            c.move(to: CGPoint(x: m.x, y: m.y - 8)); c.addLine(to: CGPoint(x: m.x, y: m.y - 1)); c.strokePath()
        case .goBack:
            for dx: CGFloat in [-5, 0, 5] { c.fillEllipse(in: CGRect(x: m.x + dx - 1.5, y: m.y - 1.5, width: 3, height: 3)) }
        case .logIn:
            c.move(to: CGPoint(x: m.x - 7, y: m.y + 1)); c.addLine(to: CGPoint(x: m.x, y: m.y - 6))
            c.addLine(to: CGPoint(x: m.x + 7, y: m.y + 1)); c.strokePath()
            c.stroke(CGRect(x: m.x - 5, y: m.y, width: 10, height: 7))
        }
    }
}

/// The person's picture: a white square with a thin rim, with an initial in it where there is no picture.
@MainActor
final class UserPictureView: NSView {
    var initial: String { didSet { needsDisplay = true } }
    init(initial: String, frame: NSRect) { self.initial = initial; super.init(frame: frame) }
    required init?(coder: NSCoder) { nil }
    override var isFlipped: Bool { true }
    override func draw(_ dirtyRect: NSRect) {
        guard let c = NSGraphicsContext.current?.cgContext else { return }
        c.setFillColor(CGColor(gray: 1, alpha: 1)); c.fill(bounds)
        c.setStrokeColor(CGColor(gray: 0.72, alpha: 1)); c.stroke(bounds.insetBy(dx: 0.5, dy: 0.5))
        c.setFillColor(CGColor(red: 0.55, green: 0.62, blue: 0.75, alpha: 1))
        let head = CGRect(x: bounds.midX - 8, y: 9, width: 16, height: 16)
        c.fillEllipse(in: head)
        c.fillEllipse(in: CGRect(x: bounds.midX - 15, y: 28, width: 30, height: 30))
    }
}

/// The whole panel for one screen of the model.
@MainActor
@Responder
public final class GreeterPanelView: NSView {
    public static let width: CGFloat = 480
    public static func height(for screen: GreeterModel.Screen) -> CGFloat {
        if case .users = screen { return 340 }
        return 352
    }

    public override var isFlipped: Bool { true }
    public private(set) var model: GreeterModel
    public let password = NSSecureTextField(frame: .zero)
    public var onAction: (GreeterAction) -> Void = { _ in }
    public var onLogIn: (String) -> Void = { _ in }
    /// The person moved the panel on (chose someone, went back): the owner of the model follows.
    public var onChange: (GreeterModel) -> Void = { _ in }
    public private(set) var restart: RoundGlyphButton?
    public private(set) var shutDown: RoundGlyphButton?
    public private(set) var goBack: RoundGlyphButton?
    public private(set) var logIn: RoundGlyphButton?
    private let background = PinstripeView(frame: .zero)

    public init(model: GreeterModel) {
        self.model = model
        super.init(frame: NSRect(x: 0, y: 0, width: Self.width, height: Self.height(for: model.screen)))
        rebuild()
    }
    public required init?(coder: NSCoder) { nil }

    public func set(model: GreeterModel) {
        self.model = model
        frame.size.height = Self.height(for: model.screen)
        rebuild()
        // The keyboard goes to the password where there is one, to the panel (the list's keys) where not.
        window?.makeFirstResponder(password.superview == nil ? self : password)
    }

    private func label(_ s: String, _ r: NSRect, size: CGFloat, alignment: NSTextAlignment = .center,
                       gray: CGFloat? = nil, bold: Bool = false) {
        let t = NSTextField(labelWithString: s)
        t.font = bold ? NSFont.boldSystemFont(ofSize: size) : NSFont.systemFont(ofSize: size)
        t.alignment = alignment
        if let gray { t.textColor = NSColor(calibratedWhite: gray, alpha: 1) }
        t.frame = r
        addSubview(t)
    }

    private func rebuild() {
        subviews.forEach { $0.removeFromSuperview() }
        restart = nil; shutDown = nil; goBack = nil; logIn = nil
        background.frame = bounds
        addSubview(background)
        // Our mark above the product's name and the computer's (the owner's panther head: PHASE4 P4.0e).
        addSubview(MarkView(frame: NSRect(x: 205, y: 15, width: 80, height: 80)))
        label("Otorongo", NSRect(x: 100, y: 96, width: 280, height: 56), size: 40)
        label(model.computerName, NSRect(x: 100, y: 150, width: 280, height: 16), size: 11, gray: 0.6)
        switch model.screen {
        case .users(let selected):
            let u = model.users[min(selected, model.users.count - 1)]
            person(u, top: 193)
            restart = round(.restart, "Restart", centreX: 202, top: 279, caption: nil)
            shutDown = round(.shutDown, "Shut Down", centreX: 288, top: 279, caption: nil)
            restart?.onClick = { [weak self] in self?.onAction(.restart) }
            shutDown?.onClick = { [weak self] in self?.onAction(.shutDown) }
        case .password(let u):
            person(u, top: 189)
            password.frame = NSRect(x: 190, y: 256, width: 100, height: 22)
            password.stringValue = ""
            password.target = self
            password.action = Selector("returnPressed:")
            addSubview(password)
            label(model.message ?? "Password", NSRect(x: 140, y: 280, width: 200, height: 14), size: 11)
            goBack = round(.goBack, "Go Back", centreX: 67, top: 293, caption: nil)
            logIn = round(.logIn, "Log In", centreX: 421, top: 292, caption: nil)
            goBack?.onClick = { [weak self] in self?.back() }
            logIn?.onClick = { [weak self] in self?.submit() }
        case .loggingIn(let u):
            person(u, top: 189)
            let bar = NSProgressIndicator(frame: NSRect(x: 178, y: 275, width: 124, height: 16))
            bar.isIndeterminate = true
            addSubview(bar)
            bar.startAnimation(nil)
            label("Logging In\u{2026}", NSRect(x: 140, y: 298, width: 200, height: 16), size: 11)
        }
    }

    private func person(_ u: GreeterUser, top: CGFloat) {
        addSubview(UserPictureView(initial: String(u.fullName.prefix(1)), frame: NSRect(x: 172, y: top, width: 48, height: 48)))
        label(u.fullName, NSRect(x: 234, y: top + 16, width: 220, height: 16), size: 13, alignment: .left)
    }

    private func round(_ g: RoundGlyphButton.Glyph, _ caption: String, centreX: CGFloat, top: CGFloat, caption _: String?) -> RoundGlyphButton {
        let b = RoundGlyphButton(g, caption: caption, frame: NSRect(x: centreX - 40, y: top, width: 80, height: 46))
        addSubview(b)
        return b
    }

    @IBAction public func returnPressed(_ sender: Any?) { submit() }

    func submit() { onLogIn(password.stringValue) }

    func back() {
        var m = model
        m.goBack()
        change(m)
    }

    private func change(_ m: GreeterModel) { set(model: m); onChange(m) }

    public override var acceptsFirstResponder: Bool { true }

    /// On the list: Return chooses the person, the arrows move; Escape on the password goes back.
    public override func keyDown(with event: NSEvent) {
        var m = model
        switch (event.characters ?? "", model.screen) {
        case ("\r", .users), ("\n", .users): m.chooseSelected()
        case ("\u{1b}", .password): m.goBack()
        default:
            switch event.keyCode {
            case 125, 124: m.moveSelection(by: 1)
            case 126, 123: m.moveSelection(by: -1)
            default: super.keyDown(with: event); return
            }
        }
        change(m)
    }

    public override func mouseDown(with event: NSEvent) {
        // A click on the name on the list chooses that person.
        if case .users = model.screen {
            let p = convert(event.locationInWindow, from: nil)
            if p.y > 185 && p.y < 250 { var m = model; m.chooseSelected(); change(m) }
        }
    }
}
