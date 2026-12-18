// SPDX-License-Identifier: BSD-2-Clause
//
// Picture files as bytes. The fixtures are 8x6 or 16x16 files written once by
// ImageMagick from a known pattern (their bytes are not copyrightable data of
// anyone's); the decoders must give the pattern's pixels back, and refuse
// files that lie.

import Foundation
import Testing
@_spi(Otorongo) @testable import CoreGraphics

private func fixture(_ s: String) -> Data { Data(base64Encoded: s)! }
private let gifFixture = "R0lGODlhCAAGAPUAAAAAACAAFAAoFCAoKEAAKGAAPEAoPABQKCBQPAB4PGAoUCB4UEBQUGBQZEB4ZGB4eIAAUKAAZIAoZKAoeMAAeIBQeACgUCCgZECgeADIZCDIeOAAjMAojOAooKBQjIB4jKB4oMBQoOBQtMB4tOB4yGCgjEDIjGDIoICgoKCgtIDItMCgyOCg3KDIyMDI3ODI8AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAACH5BAAAAAAALAAAAAAIAAYAAAYsQECAUIBEKBvBwKCQTDidA4LRqHhCosTC8fiARiTLBVNCpVasjMZ0UrVcryAAOw=="
private let gifInterlacedFixture = "R0lGODlhCAAGAPUAAAAAACAAFAAoFCAoKEAAKGAAPEAoPABQKCBQPAB4PGAoUCB4UEBQUGBQZEB4ZGB4eIAAUKAAZIAoZKAoeMAAeIBQeACgUCCgZECgeADIZCDIeOAAjMAojOAooKBQjIB4jKB4oMBQoOBQtMB4tOB4yGCgjEDIjGDIoICgoKCgtIDItMCgyOCg3KDIyMDI3ODI8AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAACH5BAAAAAAALAAAAAAIAAYAQAYsQECAUIBEKBvLBVNCpVasA4LRqHhCIsHAoJBMOJ3EwvH4gEakjMZ0UrVcryAAOw=="
private let tiffRawFixture = "SUkqAJgAAAAAAAAgABRAAChgADyAAFCgAGTAAHjgAIwAKBQgKChAKDxgKFCAKGSgKHjAKIzgKKAAUCggUDxAUFBgUGSAUHigUIzAUKDgULQAeDwgeFBAeGRgeHiAeIygeKDAeLTgeMgAoFAgoGRAoHhgoIyAoKCgoLTAoMjgoNwAyGQgyHhAyIxgyKCAyLSgyMjAyNzgyPAPAAABAwABAAAACAAAAAEBAwABAAAABgAAAAIBAwADAAAAUgEAAAMBAwABAAAAAQAAAAYBAwABAAAAAgAAAAoBAwABAAAAAQAAABEBBAABAAAACAAAABIBAwABAAAAAQAAABUBAwABAAAAAwAAABYBAwABAAAABgAAABcBBAABAAAAkAAAABwBAwABAAAAAQAAACkBAwACAAAAAAABAD4BBQACAAAAiAEAAD8BBQAGAAAAWAEAAAAAAAAIAAgACACF61EAAACAAMP1qAAAAAACzcxMAAAAAAHNzEwAAACAAM3MTAAAAAACj8L1AAAAABA3GqAAAAAAAiuHCgAAACAA"
private let tiffPackBitsFixture = "SUkqAJwAAAD+ABQgABRAAChgADyAAFCgAGTAAHjgAIwXACgUICgoQCg8YChQgChkoCh4wCiM4CigFwBQKCBQPEBQUGBQZIBQeKBQjMBQoOBQtBcAeDwgeFBAeGRgeHiAeIygeKDAeLTgeMgMAKBQIKBkQKB4YKCMgP2gBrTAoMjgoNwXAMhkIMh4QMiMYMiggMi0oMjIwMjc4MjwDwAAAQMAAQAAAAgAAAABAQMAAQAAAAYAAAACAQMAAwAAAFYBAAADAQMAAQAAAAWAAAAGAQMAAQAAAAIAAAAKAQMAAQAAAAEAAAARAQQAAQAAAAgAAAASAQMAAQAAAAEAAAAVAQMAAQAAAAMAAAAWAQMAAQAAAAYAAAAXAQQAAQAAAJQAAAAcAQMAAQAAAAEAAAApAQMAAgAAAAAAAQA+AQUAAgAAAIwBAAA/AQUABgAAAFwBAAAAAAAACAAIAAgAhetRAAAAgADD9agAAAAAAs3MTAAAAAABzcxMAAAAgADNzEwAAAAAAo/C9QAAAAAQNxqgAAAAAAIrhwoAAAAgAA=="
private let tiffLZWFixture = "SUkqADwAAACAACBCAABSCQaCweFQmCgAUQiIQuIwwKAAoCiJRmKQcAHgeRqJyEAKAoSCTQ1kGSTyGDwEEAAAAQMAAQAAAAgAAAABAQMAAQAAAAYAAAACAQMAAwAAAAIBAAADAQMAAQAAAAUAAAAGAQMAAQAAAAIAAAAKAQMAAQAAAAEAAAARAQQAAQAAAAgAAAASAQMAAQAAAAEAAAAVAQMAAQAAAAMAAAAWAQMAAQAAAAYAAAAXAQQAAQAAADQAAAAcAQMAAQAAAAEAAAApAQMAAgAAAAAAAQA9AQMAAQAAAAIAAAA+AQUAAgAAADgBAAA/AQUABgAAAAgBAAAAAAAACAAIAAgAhetRAAAAgADD9agAAAAAAs3MTAAAAAABzcxMAAAAgADNzEwAAAAAAo/C9QAAAAAQNxqgAAAAAAIrhwoAAAAgAA=="
private let tiffLZWPredictorFixture = "SUkqADwAAACAACBCAABSCQaCweFQmCgAUQiIQuIwwKAAoCiJRmKQcAHgeRqJyEAKAoSCTQ1kGSTyGDwEEAAAAQMAAQAAAAgAAAABAQMAAQAAAAYAAAACAQMAAwAAAAIBAAADAQMAAQAAAAUAAAAGAQMAAQAAAAIAAAAKAQMAAQAAAAEAAAARAQQAAQAAAAgAAAASAQMAAQAAAAEAAAAVAQMAAQAAAAMAAAAWAQMAAQAAAAYAAAAXAQQAAQAAADQAAAAcAQMAAQAAAAEAAAApAQMAAgAAAAAAAQA9AQMAAQAAAAIAAAA+AQUAAgAAADgBAAA/AQUABgAAAAgBAAAAAAAACAAIAAgAhetRAAAAgADD9agAAAAAAs3MTAAAAAABzcxMAAAAgADNzEwAAAAAAo/C9QAAAAAQNxqgAAAAAAIrhwoAAAAgAA=="
private let tiffGrayFixture = "SUkqADgAAAAAHjxaeJa00gMhP117mbfVBiRCYH6cutgJJ0VjgZ+92wwqSGaEosDeDy1LaYelw+ENAAABAwABAAAACAAAAAEBAwABAAAABgAAAAIBAwABAAAACAAAAAMBAwABAAAAAQAAAAYBAwABAAAAAQAAAAoBAwABAAAAAQAAABEBBAABAAAACAAAABIBAwABAAAAAQAAABUBAwABAAAAAQAAABYBAwABAAAABgAAABcBBAABAAAAMAAAABwBAwABAAAAAQAAACkBAwACAAAAAAABAAAAAAA="
private let tiffBilevelFixture = "SUkqAA4AAAAHBwcPDw8NAAABAwABAAAACAAAAAEBAwABAAAABgAAAAIBAwABAAAAAQAAAAMBAwABAAAAAQAAAAYBAwABAAAAAQAAAAoBAwABAAAAAQAAABEBBAABAAAACAAAABIBAwABAAAAAQAAABUBAwABAAAAAQAAABYBAwABAAAABgAAABcBBAABAAAABgAAABwBAwABAAAAAQAAACkBAwACAAAAAAABAAAAAAA="
private let tiffPaletteFixture = "SUkqABQAAAAAVgBaAGoD6g/+//8QAAABAwABAAAACAAAAAEBAwABAAAABgAAAAIBAwABAAAAAgAAAAMBAwABAAAAAQAAAAYBAwABAAAAAwAAAAoBAwABAAAAAQAAABEBBAABAAAACAAAABIBAwABAAAAAQAAABUBAwABAAAAAQAAABYBAwABAAAABgAAABcBBAABAAAADAAAABwBAwABAAAAAQAAACkBAwACAAAAAAABAD4BBQACAAAAIgEAAD8BBQAGAAAA8gAAAEABAwAMAAAA2gAAAAAAAAAwMOuVwMBwcDw8xRpQULS0PDwVa6CgoKCF61EAAACAAMP1qAAAAAACzcxMAAAAAAHNzEwAAACAAM3MTAAAAAACj8L1AAAAABA3GqAAAAAAAiuHCgAAACAA"
private let jpegColourFixture = "/9j/4AAQSkZJRgABAQAAAQABAAD/2wBDAAMCAgICAgMCAgIDAwMDBAYEBAQEBAgGBgUGCQgKCgkICQkKDA8MCgsOCwkJDRENDg8QEBEQCgwSExIQEw8QEBD/2wBDAQMDAwQDBAgEBAgQCwkLEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBD/wAARCAAQABADAREAAhEBAxEB/8QAFQABAQAAAAAAAAAAAAAAAAAAAAf/xAAUEAEAAAAAAAAAAAAAAAAAAAAA/8QAFgEBAQEAAAAAAAAAAAAAAAAAAAYI/8QAFBEBAAAAAAAAAAAAAAAAAAAAAP/aAAwDAQACEQMRAD8AhSabdAAAf//Z"
private let jpegGrayFixture = "/9j/4AAQSkZJRgABAQAAAQABAAD/2wBDAAMCAgICAgMCAgIDAwMDBAYEBAQEBAgGBgUGCQgKCgkICQkKDA8MCgsOCwkJDRENDg8QEBEQCgwSExIQEw8QEBD/wAALCAAQABABAREA/8QAFQABAQAAAAAAAAAAAAAAAAAAAAL/xAAUEAEAAAAAAAAAAAAAAAAAAAAA/9oACAEBAAA/AIAf/9k="
private let pattern: [UInt8] = [0,0,0,32,0,20,64,0,40,96,0,60,128,0,80,160,0,100,192,0,120,224,0,140,0,40,20,32,40,40,64,40,60,96,40,80,128,40,100,160,40,120,192,40,140,224,40,160,0,80,40,32,80,60,64,80,80,96,80,100,128,80,120,160,80,140,192,80,160,224,80,180,0,120,60,32,120,80,64,120,100,96,120,120,128,120,140,160,120,160,192,120,180,224,120,200,0,160,80,32,160,100,64,160,120,96,160,140,128,160,160,160,160,180,192,160,200,224,160,220,0,200,100,32,200,120,64,200,140,96,200,160,128,200,180,160,200,200,192,200,220,224,200,240]
private let grayPattern: [UInt8] = [0,30,60,90,120,150,180,210,3,33,63,93,123,153,183,213,6,36,66,96,126,156,186,216,9,39,69,99,129,159,189,219,12,42,72,102,132,162,192,222,15,45,75,105,135,165,195,225]
private let palettePattern: [UInt8] = [48,60,60,48,60,60,48,60,60,48,60,60,149,27,107,149,27,107,149,27,107,192,80,160,48,60,60,48,60,60,48,60,60,48,60,60,149,27,107,149,27,107,192,80,160,192,80,160,48,60,60,48,60,60,48,60,60,48,60,60,149,27,107,192,80,160,192,80,160,192,80,160,48,60,60,48,60,60,48,60,60,112,180,160,112,180,160,192,80,160,192,80,160,192,80,160,48,60,60,48,60,60,112,180,160,112,180,160,112,180,160,112,180,160,112,180,160,192,80,160,112,180,160,112,180,160,112,180,160,112,180,160,112,180,160,112,180,160,112,180,160,112,180,160]
private let bilevelPattern: [UInt8] = [0,0,0,0,0,255,255,255,0,0,0,0,0,255,255,255,0,0,0,0,0,255,255,255,0,0,0,0,255,255,255,255,0,0,0,0,255,255,255,255,0,0,0,0,255,255,255,255]

/// The straight RGBA bytes of a decoded image, as the decoder produced them.
private func rgb(_ image: CGImage) -> [UInt8] {
    let bytes = [UInt8](image.dataProvider!.data!)
    var out: [UInt8] = []
    for i in stride(from: 0, to: bytes.count, by: 4) { out += [bytes[i], bytes[i + 1], bytes[i + 2]] }
    return out
}
private func grayOf(_ image: CGImage) -> [UInt8] { stride(from: 0, to: rgb(image).count, by: 3).map { rgb(image)[$0] } }

@Suite struct ImageDecodingTests {
    @Test func formatsAreToldByTheirFirstBytes() {
        #expect(ImageFormat(sniffing: [0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0]) == .png)
        #expect(ImageFormat(sniffing: [0xFF, 0xD8, 0xFF, 0xE0]) == .jpeg)
        #expect(ImageFormat(sniffing: Array("GIF89a".utf8)) == .gif)
        #expect(ImageFormat(sniffing: [0x49, 0x49, 0x2A, 0x00]) == .tiff)
        #expect(ImageFormat(sniffing: [0x4D, 0x4D, 0x00, 0x2A]) == .tiff)
        #expect(ImageFormat(sniffing: Array("hello".utf8)) == nil)
        #expect(ImageFormat(sniffing: []) == nil)
    }

    @Test func gifGivesItsPixels() throws {
        for f in [gifFixture, gifInterlacedFixture] {
            let image = try #require(CGImage.decode(fixture(f)))
            #expect(image.width == 8 && image.height == 6)
            #expect(rgb(image) == pattern)
        }
    }

    @Test func tiffGivesItsPixelsWhateverTheCompression() throws {
        for f in [tiffRawFixture, tiffPackBitsFixture, tiffLZWFixture, tiffLZWPredictorFixture] {
            let image = try #require(CGImage.decode(fixture(f)))
            #expect(image.width == 8 && image.height == 6)
            #expect(rgb(image) == pattern)
        }
        #expect(grayOf(try #require(CGImage.decode(fixture(tiffGrayFixture)))) == grayPattern)
        #expect(grayOf(try #require(CGImage.decode(fixture(tiffBilevelFixture)))) == bilevelPattern)
        let pal = rgb(try #require(CGImage.decode(fixture(tiffPaletteFixture))))
        #expect(pal == palettePattern, "\(pal.prefix(24)) vs \(palettePattern.prefix(24))")
    }

    @Test func jpegGivesItsColour() throws {
        let c = try #require(CGImage.decode(fixture(jpegColourFixture)))
        #expect(c.width == 16 && c.height == 16)
        let p = rgb(c)
        #expect(abs(Int(p[0]) - 200) < 4 && abs(Int(p[1]) - 30) < 4 && abs(Int(p[2]) - 60) < 4)
        let g = try #require(CGImage.decode(fixture(jpegGrayFixture)))
        #expect(abs(Int(rgb(g)[0]) - 128) < 4)
    }

    @Test func damagedFilesGiveNilNotACrash() {
        for f in [gifFixture, gifInterlacedFixture, tiffRawFixture, tiffPackBitsFixture, tiffLZWFixture, tiffPaletteFixture, jpegColourFixture] {
            let whole = [UInt8](fixture(f))
            // Every cut of the file, and every byte of its head damaged.
            for n in stride(from: 0, to: whole.count, by: 3) { _ = CGImage.decode(Data(whole[0..<n])) }
            for i in 0..<min(whole.count, 120) {
                var d = whole; d[i] ^= 0xFF
                _ = CGImage.decode(Data(d))
            }
        }
        #expect(CGImage.decode(Data()) == nil)
        #expect(CGImage.decode(Data("GIF89a".utf8)) == nil)
        // A TIFF whose strip claims to lie past the end of the file.
        var t = [UInt8](fixture(tiffRawFixture))
        t[4] = 0xFF; t[5] = 0xFF
        #expect(CGImage.decode(Data(t)) == nil)
    }

    @Test func aHugeClaimedSizeIsRefused() {
        // A GIF screen of 65535 x 65535.
        var g = [UInt8](Array("GIF89a".utf8)) + [0xFF, 0xFF, 0xFF, 0xFF, 0x00, 0, 0]
        g += [0x2C, 0, 0, 0, 0, 0xFF, 0xFF, 0xFF, 0xFF, 0, 2, 0]
        #expect(CGImage.decode(Data(g)) == nil)
    }
}
