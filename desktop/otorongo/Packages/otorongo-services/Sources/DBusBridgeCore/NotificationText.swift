// SPDX-License-Identifier: BSD-2-Clause
//
// What an application's notification says, made safe to show (PHASE4 S7.N):
// pure functions on bytes. D-Bus has checked that a string is UTF-8; this
// makes it a bounded line or paragraph with no markup and no control codes,
// and an image of any pixel format a bounded picture of one format.

import DBusWire
@_spi(Otorongo) import OtoIPC

enum NotificationText {
    /// `bytes` as plain text: for a one-line text, newlines are spaces; for
    /// a paragraph they stay. With `markup`, what the specification's markup
    /// subset (b, i, u, a, img) and any other tag would do is dropped: the
    /// banner draws plain text only, so the server says it has no
    /// `body-markup`, and the tags go. Entities are then read as text. Cut
    /// to at most `most` bytes, never inside a character.
    static func plain(_ bytes: [UInt8], most: Int, oneLine: Bool, markup: Bool = false) -> String {
        var out: [UInt8] = []
        out.reserveCapacity(min(bytes.count, most + 4))
        var i = 0
        while i < bytes.count, out.count < most + 8 {
            let b = bytes[i]
            if markup, b == UInt8(ascii: "<"), let end = bytes[(i + 1)...].firstIndex(of: UInt8(ascii: ">")) {
                i = end + 1
                continue
            }
            if markup, b == UInt8(ascii: "&"), let (byte, length) = entity(bytes, at: i) {
                out.append(byte)
                i += length
                continue
            }
            switch b {
            case 0x0A: out.append(oneLine ? 0x20 : 0x0A)
            case 0..<0x20, 0x7F: out.append(0x20)
            default: out.append(b)
            }
            i += 1
        }
        if out.count > most {
            var end = most
            while end > 0, out[end] & 0xC0 == 0x80 { end -= 1 }
            out.removeSubrange(end...)
        }
        return String(decoding: out, as: UTF8.self)
    }

    private static let entities: [([UInt8], UInt8)] = [
        (Array("&amp;".utf8), UInt8(ascii: "&")), (Array("&lt;".utf8), UInt8(ascii: "<")),
        (Array("&gt;".utf8), UInt8(ascii: ">")), (Array("&quot;".utf8), UInt8(ascii: "\"")),
        (Array("&apos;".utf8), UInt8(ascii: "'")),
    ]

    private static func entity(_ bytes: [UInt8], at i: Int) -> (UInt8, Int)? {
        for (name, byte) in entities where bytes[i...].starts(with: name) { return (byte, name.count) }
        return nil
    }

    /// The most pixels in an image an application may send.
    static let maxSourceSide = 1024

    /// `image-data`'s `(iiibiiay)`: width, height, row stride, has alpha,
    /// bits per sample, channels, pixels. Eight bits and three channels (or
    /// four with alpha) only; the picture is made at most
    /// `NotificationWire.maxImageSide` on a side by taking the nearest
    /// pixel, and premultiplied BGRA. Nil for anything else or anything
    /// that doesn't add up.
    static func image(_ value: DBusValue) -> NotificationWire.Image? {
        guard case .structure(let f) = value, f.count == 7,
              case .int32(let w) = f[0], case .int32(let h) = f[1], case .int32(let stride) = f[2],
              case .boolean(let alpha) = f[3], case .int32(let bits) = f[4], case .int32(let channels) = f[5],
              let data = bytes(f[6]),
              bits == 8, channels == (alpha ? 4 : 3),
              (1...Int32(maxSourceSide)).contains(w), (1...Int32(maxSourceSide)).contains(h) else { return nil }
        let width = Int(w), height = Int(h), rowStride = Int(stride), step = Int(channels)
        guard rowStride >= width * step, rowStride <= (maxSourceSide + 1) * 4,
              data.count >= rowStride * (height - 1) + width * step else { return nil }
        let side = NotificationWire.maxImageSide
        let outW = min(width, side), outH = min(height, side)
        var pixels = [UInt8](repeating: 0, count: outW * outH * 4)
        for y in 0..<outH {
            let sy = y * height / outH
            for x in 0..<outW {
                let at = sy * rowStride + (x * width / outW) * step
                let r = Int(data[at]), g = Int(data[at + 1]), b = Int(data[at + 2])
                let a = alpha ? Int(data[at + 3]) : 255
                let o = (y * outW + x) * 4
                pixels[o] = UInt8((b * a + 127) / 255)
                pixels[o + 1] = UInt8((g * a + 127) / 255)
                pixels[o + 2] = UInt8((r * a + 127) / 255)
                pixels[o + 3] = UInt8(a)
            }
        }
        return NotificationWire.Image(width: outW, height: outH, pixels: pixels)
    }

    private static func bytes(_ v: DBusValue) -> [UInt8]? {
        switch v {
        case .bytes(let b): return b
        case .array(_, let items):
            var out: [UInt8] = []
            for case .byte(let b) in items { out.append(b) }
            return out.count == items.count ? out : nil
        default: return nil
        }
    }
}
