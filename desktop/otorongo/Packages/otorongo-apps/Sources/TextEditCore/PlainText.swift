// SPDX-License-Identifier: BSD-2-Clause
//
// Plain text files, read as bytes: a byte-order mark names UTF-8 or UTF-16;
// else valid UTF-8 is UTF-8; else every byte is a Latin-1 character (a file
// from a Mac of Jaguar's day may be Mac Roman, which no byte test can tell
// from Latin-1, so the choice is the simplest that loses no byte). Line ends
// are read as LF, whichever of CR, LF or CRLF the file had.

import Foundation

public enum PlainText {
    public static func decode(_ data: Data) -> String {
        let b = [UInt8](data)
        var units: [UInt16]
        if b.starts(with: [0xEF, 0xBB, 0xBF]) {
            units = Array(String(decoding: b.dropFirst(3), as: UTF8.self).utf16)
        } else if b.starts(with: [0xFE, 0xFF]) || b.starts(with: [0xFF, 0xFE]) {
            let big = b[0] == 0xFE
            var u: [UInt16] = []
            var i = 2
            while i + 1 < b.count {
                u.append(big ? UInt16(b[i]) << 8 | UInt16(b[i + 1]) : UInt16(b[i + 1]) << 8 | UInt16(b[i]))
                i += 2
            }
            units = u
        } else if let s = String(validatingUTF8: b) {
            units = Array(s.utf16)
        } else {
            units = b.map { UInt16($0) }
        }
        // CRLF and CR to LF.
        var out: [UInt16] = []
        out.reserveCapacity(units.count)
        var i = 0
        while i < units.count {
            if units[i] == 0x0D {
                out.append(0x0A)
                if i + 1 < units.count, units[i + 1] == 0x0A { i += 1 }
            } else { out.append(units[i]) }
            i += 1
        }
        return String(decoding: out, as: UTF16.self)
    }

    public static func encode(_ string: String) -> Data { Data(string.utf8) }
}

extension String {
    /// Valid UTF-8, nil if the bytes are not.
    fileprivate init?(validatingUTF8 bytes: [UInt8]) {
        guard let s = String(validating: bytes, as: UTF8.self) else { return nil }
        self = s
    }
}
