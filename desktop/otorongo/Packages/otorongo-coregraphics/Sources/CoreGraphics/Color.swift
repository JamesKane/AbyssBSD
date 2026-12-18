// SPDX-License-Identifier: BSD-2-Clause
//
// Colour spaces and colours. The v1 backend composites in sRGB, so every
// colour is converted to sRGB-encoded components when it is used: linear
// spaces are encoded, and the Gamma 2.2 gray space is decoded with 2.2 and
// re-encoded with sRGB's curve. Device spaces are treated as sRGB.

import Foundation

public final class CGColorSpace: Sendable {
    public enum Model: Int32, Sendable { case unknown = -1, monochrome = 0, rgb = 1 }

    // Apple's names (CFString constants on a Mac; String here).
    public static let sRGB = "kCGColorSpaceSRGB"
    public static let genericRGBLinear = "kCGColorSpaceGenericRGBLinear"
    public static let linearSRGB = "kCGColorSpaceLinearSRGB"
    public static let genericGrayGamma2_2 = "kCGColorSpaceGenericGrayGamma2_2"
    public static let linearGray = "kCGColorSpaceLinearGray"

    enum Transfer: Sendable { case sRGB, linear, gamma22 }

    public let model: Model
    public let name: String?
    let transfer: Transfer

    init(model: Model, name: String?, transfer: Transfer) {
        self.model = model; self.name = name; self.transfer = transfer
    }

    public convenience init?(name: String) {
        switch name {
        case CGColorSpace.sRGB: self.init(model: .rgb, name: name, transfer: .sRGB)
        case CGColorSpace.genericRGBLinear, CGColorSpace.linearSRGB: self.init(model: .rgb, name: name, transfer: .linear)
        case CGColorSpace.genericGrayGamma2_2: self.init(model: .monochrome, name: name, transfer: .gamma22)
        case CGColorSpace.linearGray: self.init(model: .monochrome, name: name, transfer: .linear)
        default: return nil
        }
    }

    public var numberOfComponents: Int { model == .rgb ? 3 : 1 }

    static let deviceRGB = CGColorSpace(model: .rgb, name: nil, transfer: .sRGB)
    static let deviceGray = CGColorSpace(model: .monochrome, name: nil, transfer: .sRGB)
    static let sRGBSpace = CGColorSpace(name: CGColorSpace.sRGB)!
    static let gray22 = CGColorSpace(name: CGColorSpace.genericGrayGamma2_2)!

    /// One component in this space → sRGB-encoded.
    func toSRGB(_ v: CGFloat) -> CGFloat {
        let c = min(max(v, 0), 1)
        switch transfer {
        case .sRGB: return c
        case .linear: return Self.encode(c)
        case .gamma22: return Self.encode(pow(c, 2.2))
        }
    }

    /// The sRGB transfer curve, both ways (ColorMath has the one copy).
    static func encode(_ l: CGFloat) -> CGFloat { CGFloat(ColorMath.srgbEncode(Double(l))) }
    static func decode(_ s: CGFloat) -> CGFloat { CGFloat(ColorMath.srgbDecode(Double(s))) }
}

public func CGColorSpaceCreateDeviceRGB() -> CGColorSpace { CGColorSpace.deviceRGB }
public func CGColorSpaceCreateDeviceGray() -> CGColorSpace { CGColorSpace.deviceGray }

public final class CGColor: Sendable, Equatable {
    public let colorSpace: CGColorSpace?
    /// The colour's components followed by alpha.
    public let components: [CGFloat]?
    public var numberOfComponents: Int { components?.count ?? 0 }
    public var alpha: CGFloat { components?.last ?? 1 }

    public init?(colorSpace space: CGColorSpace, components: UnsafePointer<CGFloat>) {
        let n = space.numberOfComponents + 1
        self.colorSpace = space
        self.components = unsafe Array(UnsafeBufferPointer(start: components, count: n))
    }

    init(space: CGColorSpace, comps: [CGFloat]) {
        colorSpace = space
        components = comps
    }

    public convenience init(red: CGFloat, green: CGFloat, blue: CGFloat, alpha: CGFloat) {
        self.init(space: .sRGBSpace, comps: [red, green, blue, alpha])
    }
    public convenience init(srgbRed red: CGFloat, green: CGFloat, blue: CGFloat, alpha: CGFloat) {
        self.init(red: red, green: green, blue: blue, alpha: alpha)
    }
    public convenience init(gray: CGFloat, alpha: CGFloat) {
        self.init(space: .gray22, comps: [gray, alpha])
    }

    public static let black = CGColor(gray: 0, alpha: 1)
    public static let white = CGColor(gray: 1, alpha: 1)
    public static let clear = CGColor(gray: 0, alpha: 0)

    public func copy(alpha: CGFloat) -> CGColor? {
        guard let s = colorSpace, var c = components else { return nil }
        c[c.count - 1] = alpha
        return CGColor(space: s, comps: c)
    }

    public static func == (l: CGColor, r: CGColor) -> Bool {
        l.components == r.components && l.colorSpace?.model == r.colorSpace?.model
            && l.colorSpace?.name == r.colorSpace?.name
    }

    /// sRGB-encoded r, g, b, a (unpremultiplied), whatever the colour's space.
    @_spi(Otorongo) public var srgba: (r: Double, g: Double, b: Double, a: Double) {
        guard let s = colorSpace, let c = components, c.count == s.numberOfComponents + 1 else { return (0, 0, 0, 1) }
        let a = Double(min(max(c.last!, 0), 1))
        if s.model == .rgb {
            return (Double(s.toSRGB(c[0])), Double(s.toSRGB(c[1])), Double(s.toSRGB(c[2])), a)
        }
        let g = Double(s.toSRGB(c[0]))
        return (g, g, g, a)
    }
}
