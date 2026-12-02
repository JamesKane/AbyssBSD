// SPDX-License-Identifier: BSD-2-Clause
//
// A capture of the main display as a PNG, for `WindowServer --capture
// file.png` and anything else that wants a picture of the screen.

import Foundation
@_spi(Otorongo) import CoreGraphics

package enum Capture {
    /// `rgb` (packed, `width` × `height`) as PNG bytes; nil if it can't be
    /// encoded.
    package static func png(width: Int, height: Int, rgb: [UInt8]) -> Data? {
        guard width > 0, height > 0, rgb.count >= width * height * 3 else { return nil }
        var rgba = [UInt8](repeating: 255, count: width * height * 4)
        for i in 0..<(width * height) {
            rgba[i * 4] = rgb[i * 3]; rgba[i * 4 + 1] = rgb[i * 3 + 1]; rgba[i * 4 + 2] = rgb[i * 3 + 2]
        }
        guard let provider = CGDataProvider(data: Data(rgba)),
              let space = CGColorSpace(name: CGColorSpace.sRGB),
              let image = unsafe CGImage(width: width, height: height, bitsPerComponent: 8, bitsPerPixel: 32,
                                  bytesPerRow: width * 4, space: space,
                                  bitmapInfo: CGBitmapInfo(alphaInfo: .premultipliedLast), provider: provider,
                                  decode: nil, shouldInterpolate: false, intent: .defaultIntent)
        else { return nil }
        return image.pngData()
    }
}
