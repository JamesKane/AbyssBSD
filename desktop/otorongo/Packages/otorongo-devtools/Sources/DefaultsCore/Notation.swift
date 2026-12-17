// SPDX-License-Identifier: BSD-2-Clause
//
// What `defaults read` prints and `defaults write` takes besides the typed flags: the old-style (NeXT)
// property-list text, as Jaguar's `defaults` printed it:
//
//   {
//       name = "Jim Midnite";
//       sizes = (
//           12,
//           14
//       );
//   }
//
// A string is bare when it is made of [A-Za-z0-9_$+/:.-] and quoted otherwise; a boolean reads as 1 or 0;
// data as <hex>. The parser reads the same notation (strings only: a bare word is a string, as `defaults write`
// without a type flag makes one) and works on the bytes of its argument.

import Foundation

public enum Notation {
    /// The type name `read-type` says.
    public static func typeName(of value: Any) -> String {
        switch value {
        case is String: return "string"
        case is Data: return "data"
        case is Date: return "date"
        case is [Any]: return "array"
        case is [String: Any]: return "dictionary"
        case let n as NSNumber:
            if isBoolean(n) { return "boolean" }
            return String(cString: n.objCType) == "d" || String(cString: n.objCType) == "f" ? "float" : "integer"
        default: return "string"
        }
    }

    static func isBoolean(_ n: NSNumber) -> Bool { String(cString: n.objCType) == "c" }

    public static func text(_ value: Any) -> String {
        var out = ""
        write(value, indent: 0, to: &out)
        return out
    }

    private static func isBare(_ s: String) -> Bool {
        !s.isEmpty && s.utf8.allSatisfy { c in
            (c >= 0x30 && c <= 0x39) || (c >= 0x41 && c <= 0x5A) || (c >= 0x61 && c <= 0x7A)
                || c == 0x5F || c == 0x24 || c == 0x2B || c == 0x2F || c == 0x3A || c == 0x2E || c == 0x2D
        }
    }

    static func string(_ s: String) -> String {
        if isBare(s) { return s }
        var out = "\""
        for c in s.unicodeScalars {
            switch c {
            case "\"": out += "\\\""
            case "\\": out += "\\\\"
            case "\n": out += "\\n"
            case "\t": out += "\\t"
            case "\r": out += "\\r"
            default: out.unicodeScalars.append(c)
            }
        }
        return out + "\""
    }

    private static func write(_ value: Any, indent: Int, to out: inout String) {
        let pad = String(repeating: " ", count: indent)
        switch value {
        case let s as String: out += string(s)
        case let d as Data:
            out += "<"
            for (i, b) in d.enumerated() {
                if i > 0, i % 4 == 0 { out += " " }
                out += String(b, radix: 16).count == 1 ? "0" + String(b, radix: 16) : String(b, radix: 16)
            }
            out += ">"
        case let d as Date:
            let f = DateFormatter()
            f.locale = Locale(identifier: "en_US_POSIX"); f.timeZone = TimeZone(identifier: "UTC")
            f.dateFormat = "yyyy-MM-dd HH:mm:ss +0000"
            out += "\"" + f.string(from: d) + "\""
        case let a as [Any]:
            if a.isEmpty { out += "()"; return }
            out += "(\n"
            for (i, item) in a.enumerated() {
                out += pad + "    "
                write(item, indent: indent + 4, to: &out)
                out += i == a.count - 1 ? "\n" : ",\n"
            }
            out += pad + ")"
        case let d as [String: Any]:
            if d.isEmpty { out += "{}"; return }
            out += "{\n"
            for key in d.keys.sorted() {
                out += pad + "    " + string(key) + " = "
                write(d[key]!, indent: indent + 4, to: &out)
                out += ";\n"
            }
            out += pad + "}"
        case let n as NSNumber:
            out += isBoolean(n) ? (n.boolValue ? "1" : "0") : "\(n)"
        default: out += string("\(value)")
        }
    }

    // MARK: Parsing

    /// The array or dictionary an argument spells, or nil when it is not one (then it is a string).
    public static func parse(_ argument: String) throws(DefaultsError) -> Any? {
        var parser = Parser(bytes: Array(argument.utf8))
        parser.skipSpace()
        guard let first = parser.peek, first == UInt8(ascii: "(") || first == UInt8(ascii: "{") else { return nil }
        let value = try parser.value()
        parser.skipSpace()
        guard parser.peek == nil else { throw DefaultsError("unexpected text after the value") }
        return value
    }

    private struct Parser {
        let bytes: [UInt8]
        var i = 0
        init(bytes: [UInt8]) { self.bytes = bytes }
        var peek: UInt8? { i < bytes.count ? bytes[i] : nil }

        mutating func skipSpace() { while let c = peek, c == 0x20 || c == 0x09 || c == 0x0A || c == 0x0D { i += 1 } }

        mutating func expect(_ c: Character) throws(DefaultsError) {
            skipSpace()
            guard peek == c.asciiValue else { throw DefaultsError("expected \"\(c)\" at byte \(i)") }
            i += 1
        }

        mutating func value() throws(DefaultsError) -> Any {
            skipSpace()
            switch peek {
            case UInt8(ascii: "("):
                i += 1
                var items: [Any] = []
                skipSpace()
                if peek == UInt8(ascii: ")") { i += 1; return items }
                while true {
                    items.append(try value())
                    skipSpace()
                    if peek == UInt8(ascii: ",") { i += 1; skipSpace(); if peek == UInt8(ascii: ")") { i += 1; return items }; continue }
                    try expect(")")
                    return items
                }
            case UInt8(ascii: "{"):
                i += 1
                var dict: [String: Any] = [:]
                while true {
                    skipSpace()
                    if peek == UInt8(ascii: "}") { i += 1; return dict }
                    let key = try word()
                    try expect("=")
                    dict[key] = try value()
                    try expect(";")
                }
            default:
                return try word()
            }
        }

        mutating func word() throws(DefaultsError) -> String {
            skipSpace()
            guard let c = peek else { throw DefaultsError("the value ends too soon") }
            var out: [UInt8] = []
            if c == UInt8(ascii: "\"") {
                i += 1
                while true {
                    guard let d = peek else { throw DefaultsError("a quoted string is not closed") }
                    i += 1
                    if d == UInt8(ascii: "\"") { break }
                    if d == UInt8(ascii: "\\"), let e = peek {
                        i += 1
                        switch e {
                        case UInt8(ascii: "n"): out.append(0x0A)
                        case UInt8(ascii: "t"): out.append(0x09)
                        case UInt8(ascii: "r"): out.append(0x0D)
                        default: out.append(e)
                        }
                    } else { out.append(d) }
                }
            } else {
                while let d = peek, d != 0x20, d != 0x09, d != 0x0A, d != 0x0D, d != UInt8(ascii: ","), d != UInt8(ascii: ";"),
                      d != UInt8(ascii: "="), d != UInt8(ascii: ")"), d != UInt8(ascii: "}"), d != UInt8(ascii: "("),
                      d != UInt8(ascii: "{") {
                    out.append(d); i += 1
                }
                guard !out.isEmpty else { throw DefaultsError("expected a word at byte \(i)") }
            }
            return String(decoding: out, as: UTF8.self)
        }
    }
}
