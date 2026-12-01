// SPDX-License-Identifier: BSD-2-Clause
//
// The files a drag carries. A file's URL is made and read from the name's
// bytes, percent-encoded: a name need not be text.

@_spi(Otorongo) import AppKit

@MainActor
package enum DraggedFiles {
    /// The most taken from one drag.
    static let limit = 4096
    /// The last drag read. Another program's is read through the window
    /// system, waiting on it: once, not at every move.
    private static var last: (number: Int, files: [FilePath])?

    package static func of(_ info: any NSDraggingInfo) -> [FilePath] {
        if let last, last.number == info.draggingSequenceNumber { return last.files }
        let urls = info.draggingPasteboard.readObjects(forClasses: [NSURL.self], options: nil) as? [URL] ?? []
        let files = urls.prefix(limit).compactMap(path(of:))
        last = (info.draggingSequenceNumber, files)
        return files
    }

    /// The `file:` URL of exactly these bytes.
    package static func url(of path: FilePath) -> URL? {
        var text = "file://"
        for byte in path.bytes {
            switch byte {
            case 0x30...0x39, 0x41...0x5A, 0x61...0x7A, 0x2D, 0x2E, 0x5F, 0x7E, 0x2F:
                text.unicodeScalars.append(Unicode.Scalar(byte))
            default:
                let hex = String(byte, radix: 16, uppercase: true)
                text += "%" + (hex.count == 1 ? "0" : "") + hex
            }
        }
        return URL(string: text)
    }

    /// The bytes a `file:` URL on this machine names; nil for any other.
    package static func path(of url: URL) -> FilePath? {
        guard url.isFileURL, ["", "localhost"].contains(url.host() ?? "") else { return nil }
        var bytes: [UInt8] = []
        var encoded = url.path(percentEncoded: true).utf8.makeIterator()
        func digit(_ c: UInt8?) -> UInt8? {
            guard let c else { return nil }
            switch c {
            case 0x30...0x39: return c - 0x30
            case 0x41...0x46: return c - 0x41 + 10
            case 0x61...0x66: return c - 0x61 + 10
            default: return nil
            }
        }
        while let byte = encoded.next() {
            guard byte == UInt8(ascii: "%") else {
                bytes.append(byte)
                continue
            }
            guard let high = digit(encoded.next()), let low = digit(encoded.next()) else { return nil }
            bytes.append(high << 4 | low)
        }
        return FilePath(bytes: bytes)
    }
}
