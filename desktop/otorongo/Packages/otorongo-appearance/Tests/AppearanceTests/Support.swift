// SPDX-License-Identifier: BSD-2-Clause

import Foundation
@_spi(Otorongo) import CoreGraphics

/// A premultiplied BGRA sRGB bitmap of `w`×`h`, transparent: the canvas every
/// test draws parts on.
func bitmapContext(_ w: Int, _ h: Int) -> CGContext {
    CGContext(data: nil, width: w, height: h, bitsPerComponent: 8, bytesPerRow: 0,
              space: CGColorSpace(name: CGColorSpace.sRGB)!,
              bitmapInfo: CGImageAlphaInfo.premultipliedFirst.rawValue | CGBitmapInfo.byteOrder32Little.rawValue)!
}
