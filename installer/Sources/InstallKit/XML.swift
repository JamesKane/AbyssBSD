// SPDX-License-Identifier: BSD-2-Clause
//
// Just enough XML for GEOM's `kern.geom.confxml` (sbuf output of
// `g_conf_specific`): elements, attributes, text and the five named and the
// numeric character references. No DTD, no CDATA, no namespaces: the mesh has
// none. Parsed as bytes; names and text become strings only at the end.

/// One element of the document.
public struct XMLElement: Sendable, Equatable {
    public var name: String
    public var attributes: [String: String]
    public var children: [XMLElement]
    /// The element's own text, its children's left out, with references
    /// resolved and surrounding white space kept.
    public var text: String

    /// The first child called `name`.
    public func child(_ name: String) -> XMLElement? { children.first { $0.name == name } }
    /// Every child called `name`.
    public func children(_ name: String) -> [XMLElement] { children.filter { $0.name == name } }
    /// The trimmed text of the first child called `name`.
    public func value(_ name: String) -> String? { child(name).map { $0.text.trimmedOfSpace } }
}

/// Why a document could not be read, and where.
public struct XMLError: Error, Equatable, CustomStringConvertible {
    public var offset: Int, reason: String
    public var description: String { "XML at byte \(offset): \(reason)" }
}

extension String {
    var trimmedOfSpace: String {
        let bytes = Array(utf8)
        guard let first = bytes.firstIndex(where: { !isSpace($0) }),
              let last = bytes.lastIndex(where: { !isSpace($0) }) else { return "" }
        return String(decoding: bytes[first...last], as: UTF8.self)
    }
}

func isSpace(_ b: UInt8) -> Bool { b == 0x20 || b == 0x09 || b == 0x0A || b == 0x0D }

/// Reads `bytes` as one document and returns its root element.
public func parseXML(_ bytes: [UInt8]) throws(XMLError) -> XMLElement {
    var reader = XMLReader(bytes: bytes)
    return try reader.document()
}

private struct XMLReader {
    let bytes: [UInt8]
    var at = 0

    func fail(_ why: String) -> XMLError { XMLError(offset: at, reason: why) }

    func peek(_ s: String) -> Bool {
        var i = at
        for b in s.utf8 {
            guard i < bytes.count, bytes[i] == b else { return false }
            i += 1
        }
        return true
    }

    mutating func skipSpace() { while at < bytes.count, isSpace(bytes[at]) { at += 1 } }

    /// Skips past the next `end`, or fails.
    mutating func skip(past end: String) throws(XMLError) {
        while at < bytes.count {
            if peek(end) { at += end.utf8.count; return }
            at += 1
        }
        throw fail("unterminated, looking for \(end)")
    }

    /// Declarations, processing instructions and comments, between elements.
    mutating func skipMisc() throws(XMLError) {
        while true {
            skipSpace()
            if peek("<?") { try skip(past: "?>") }
            else if peek("<!--") { try skip(past: "-->") }
            else if peek("<!") { try skip(past: ">") }
            else { return }
        }
    }

    mutating func document() throws(XMLError) -> XMLElement {
        try skipMisc()
        guard peek("<") else { throw fail("no root element") }
        let root = try element()
        try skipMisc()
        guard at == bytes.count else { throw fail("content after the root element") }
        return root
    }

    mutating func name() throws(XMLError) -> String {
        let start = at
        while at < bytes.count {
            let b = bytes[at]
            if isSpace(b) || b == UInt8(ascii: ">") || b == UInt8(ascii: "/") || b == UInt8(ascii: "=") { break }
            at += 1
        }
        guard at > start else { throw fail("a name was expected") }
        return String(decoding: bytes[start..<at], as: UTF8.self)
    }

    /// `<name attr="v" ...>children</name>` or `<name .../>`; `at` is on `<`.
    mutating func element() throws(XMLError) -> XMLElement {
        at += 1
        var e = XMLElement(name: try name(), attributes: [:], children: [], text: "")
        while true {
            skipSpace()
            guard at < bytes.count else { throw fail("unterminated tag <\(e.name)>") }
            if peek("/>") { at += 2; return e }
            if peek(">") { at += 1; break }
            let key = try name()
            skipSpace()
            guard peek("=") else { throw fail("attribute \(key) has no value") }
            at += 1
            skipSpace()
            guard at < bytes.count, bytes[at] == UInt8(ascii: "\"") || bytes[at] == UInt8(ascii: "'") else {
                throw fail("attribute \(key)'s value is not quoted")
            }
            let quote = bytes[at]
            at += 1
            let start = at
            while at < bytes.count, bytes[at] != quote { at += 1 }
            guard at < bytes.count else { throw fail("unterminated value of \(key)") }
            e.attributes[key] = try resolve(bytes[start..<at])
            at += 1
        }
        var text: [UInt8] = []
        while true {
            guard at < bytes.count else { throw fail("<\(e.name)> is not closed") }
            if peek("</") {
                at += 2
                let closing = try name()
                guard closing == e.name else { throw fail("</\(closing)> closes <\(e.name)>") }
                skipSpace()
                guard peek(">") else { throw fail("</\(closing) is not closed") }
                at += 1
                e.text = String(decoding: text, as: UTF8.self)
                return e
            }
            if peek("<!--") { try skip(past: "-->"); continue }
            if peek("<") { e.children.append(try element()); continue }
            let start = at
            while at < bytes.count, bytes[at] != UInt8(ascii: "<") { at += 1 }
            text += Array(try resolve(bytes[start..<at]).utf8)
        }
    }

    /// Character references resolved.
    func resolve(_ raw: ArraySlice<UInt8>) throws(XMLError) -> String {
        guard raw.contains(UInt8(ascii: "&")) else { return String(decoding: raw, as: UTF8.self) }
        var out: [UInt8] = []
        var i = raw.startIndex
        while i < raw.endIndex {
            guard raw[i] == UInt8(ascii: "&") else { out.append(raw[i]); i += 1; continue }
            guard let semi = raw[i...].firstIndex(of: UInt8(ascii: ";")), semi - i <= 12 else {
                throw fail("an unterminated character reference")
            }
            let ref = String(decoding: raw[(i + 1)..<semi], as: UTF8.self)
            switch ref {
            case "lt": out.append(UInt8(ascii: "<"))
            case "gt": out.append(UInt8(ascii: ">"))
            case "amp": out.append(UInt8(ascii: "&"))
            case "quot": out.append(UInt8(ascii: "\""))
            case "apos": out.append(UInt8(ascii: "'"))
            default:
                let digits = ref.utf8.dropFirst()
                let value: UInt32? = ref.hasPrefix("#x") ? UInt32(String(decoding: digits.dropFirst(), as: UTF8.self), radix: 16)
                    : ref.hasPrefix("#") ? UInt32(String(decoding: digits, as: UTF8.self)) : nil
                guard let value, let scalar = Unicode.Scalar(value) else { throw fail("unknown reference &\(ref);") }
                out += Array(String(Character(scalar)).utf8)
            }
            i = semi + 1
        }
        return String(decoding: out, as: UTF8.self)
    }
}
