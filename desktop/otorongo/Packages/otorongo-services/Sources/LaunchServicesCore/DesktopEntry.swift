// SPDX-License-Identifier: BSD-2-Clause
//
// A freedesktop Desktop Entry, as ports install them (PHASE4 S3.2): the
// `[Desktop Entry]` group, and its `Exec` as an argument vector.
//
// Written from the Desktop Entry Specification 1.5: its pages on file naming,
// the basic format, value types, localized and recognized keys, and "The Exec
// key". What is skipped also follows ADE's `appbundles` (381a0bc4); its parser was by Character, and its
// launcher a shell script, so neither is here. Everything is read as bytes,
// and **nothing here goes near a shell**: the result is the arguments to
// execute.
//
// The file is untrusted. What the specification calls invalid is refused,
// with one leniency: a reserved character in an unquoted argument is taken as
// itself (with no shell it can do nothing else), except the quote.
//
// Localized values (`Name[fr]`) are passed over: only the default is taken.

package struct DesktopEntry: Equatable, Sendable {
    package var type = ""
    package var name = ""
    /// `Exec` with the value escapes undone; its own quoting still in it.
    package var exec = ""
    package var icon = ""
    package var tryExec = ""
    package var workingDirectory = ""
    package var startupWMClass = ""
    package var noDisplay = false
    package var isHidden = false
    package var needsTerminal = false
    package var onlyShowIn: [String] = []
    package var notShowIn: [String] = []
    package var mimeTypes: [String] = []

    package init() {}

    /// More than any entry a port installs; a bigger file is refused.
    package static let maxBytes = 256 * 1024

    // MARK: - The file

    /// Nil when the file isn't a desktop entry: too big, not UTF-8, with a
    /// NUL, without `[Desktop Entry]` first, or with that group or one of its
    /// keys twice.
    package init?(bytes: [UInt8]) {
        guard bytes.count <= Self.maxBytes, !bytes.contains(0),
              String(validatingUTF8Bytes: bytes[...]) != nil else { return nil }
        var inEntry = false, sawEntry = false, sawGroup = false
        var seen: Set<[UInt8]> = []
        for raw in bytes.split(separator: 0x0A, omittingEmptySubsequences: false) {
            // Lines end with LF; a CR before it is not part of a value.
            let line = Self.trimmed(raw)
            if line.isEmpty || line.first == UInt8(ascii: "#") { continue }
            if line.first == UInt8(ascii: "[") {
                let isEntry = line.elementsEqual("[Desktop Entry]".utf8)
                // Nothing but comments comes before it.
                if !sawGroup, !isEntry { return nil }
                if isEntry, sawEntry { return nil }
                sawGroup = true
                inEntry = isEntry
                sawEntry = sawEntry || isEntry
                continue
            }
            guard sawGroup else { return nil }
            guard inEntry, let equals = line.firstIndex(of: UInt8(ascii: "=")) else { continue }
            let key = Self.trimmed(line[line.startIndex..<equals])
            // Only A-Za-z0-9- in a key; a localized one (Name[fr]) and
            // anything else is passed over.
            guard !key.isEmpty, key.allSatisfy(Self.isKeyByte) else { continue }
            guard seen.insert(Array(key)).inserted else { return nil }
            let value = Self.trimmed(line[line.index(after: equals)...])
            switch String(decoding: key, as: UTF8.self) {
            case "Type": type = Self.string(value)
            case "Name": name = Self.string(value)
            case "Exec": exec = Self.string(value)
            case "Icon": icon = Self.string(value)
            case "TryExec": tryExec = Self.string(value)
            case "Path": workingDirectory = Self.string(value)
            case "StartupWMClass": startupWMClass = Self.string(value)
            case "NoDisplay": noDisplay = value.elementsEqual("true".utf8)
            case "Hidden": isHidden = value.elementsEqual("true".utf8)
            case "Terminal": needsTerminal = value.elementsEqual("true".utf8)
            case "OnlyShowIn": onlyShowIn = Self.list(value)
            case "NotShowIn": notShowIn = Self.list(value)
            case "MimeType": mimeTypes = Self.list(value)
            default: break
            }
        }
        guard sawEntry else { return nil }
    }

    /// The ID of the entry at `path`, relative to an `applications`
    /// directory: its slashes made dashes. Of entries with one ID, the first
    /// in the order the data directories are searched is the one.
    package static func fileID(relativePath path: String) -> String {
        String(decoding: path.utf8.map { $0 == 0x2F ? 0x2D : $0 }, as: UTF8.self)
    }

    /// Why this isn't an application a person should see, or nil when it is.
    package func skipReason(desktop: String = "Otorongo", haveTerminal: Bool = false) -> String? {
        if type != "Application" { return type.isEmpty ? "no Type" : "a \(type), not an application" }
        if isHidden { return "Hidden" }
        if noDisplay { return "NoDisplay" }
        if name.isEmpty { return "no Name" }
        if exec.isEmpty { return "no Exec" }
        if !onlyShowIn.isEmpty, !onlyShowIn.contains(desktop) { return "only for other desktops" }
        if notShowIn.contains(desktop) { return "not for \(desktop)" }
        if needsTerminal, !haveTerminal { return "needs a terminal" }
        return nil
    }

    private static func trimmed(_ bytes: ArraySlice<UInt8>) -> ArraySlice<UInt8> {
        func isSpace(_ b: UInt8) -> Bool { b == 0x20 || b == 0x09 || b == 0x0D }
        var b = bytes
        while let first = b.first, isSpace(first) { b.removeFirst() }
        while let last = b.last, isSpace(last) { b.removeLast() }
        return b
    }

    private static func isKeyByte(_ b: UInt8) -> Bool {
        switch b {
        case 0x30...0x39, 0x41...0x5A, 0x61...0x7A, 0x2D: true
        default: false
        }
    }

    /// The escapes of a string value: `\s \n \t \r \\`. Any other backslash
    /// stays as it is.
    private static func unescaped(_ value: ArraySlice<UInt8>) -> [UInt8] {
        var out: [UInt8] = []
        var i = value.startIndex
        while i < value.endIndex {
            guard value[i] == 0x5C, value.index(after: i) < value.endIndex else {
                out.append(value[i]); i = value.index(after: i); continue
            }
            let next = value[value.index(after: i)]
            switch next {
            case UInt8(ascii: "s"): out.append(0x20)
            case UInt8(ascii: "n"): out.append(0x0A)
            case UInt8(ascii: "t"): out.append(0x09)
            case UInt8(ascii: "r"): out.append(0x0D)
            case 0x5C: out.append(0x5C)
            default: out.append(0x5C); out.append(next)
            }
            i = value.index(i, offsetBy: 2)
        }
        return out
    }

    private static func string(_ value: ArraySlice<UInt8>) -> String {
        String(decoding: unescaped(value), as: UTF8.self)
    }

    /// A `;`-separated list, `\;` a semicolon in a value.
    private static func list(_ value: ArraySlice<UInt8>) -> [String] {
        var out: [String] = [], current: [UInt8] = []
        var escaped = false
        func close() {
            if !current.isEmpty { out.append(string(current[...])) }
            current = []
        }
        for b in value {
            if escaped {
                if b != UInt8(ascii: ";") { current.append(0x5C) }
                current.append(b)
                escaped = false
            } else if b == 0x5C {
                escaped = true
            } else if b == UInt8(ascii: ";") {
                close()
            } else {
                current.append(b)
            }
        }
        if escaped { current.append(0x5C) }
        close()
        return out
    }

    // MARK: - Exec

    /// One argument of `Exec`, its quoting undone.
    private struct Word {
        var bytes: [UInt8]
        var quoted: Bool
    }

    /// `Exec` split at spaces. An argument is quoted as a whole or not at
    /// all; inside quotes a backslash goes before `"` `` ` `` `$` and itself,
    /// and none of those may stand bare. Nil for anything else.
    private static func words(_ exec: [UInt8]) -> [Word]? {
        var out: [Word] = []
        var i = 0
        let quote: UInt8 = 0x22, backslash: UInt8 = 0x5C
        let special: [UInt8] = [quote, backslash, UInt8(ascii: "`"), UInt8(ascii: "$")]
        while i < exec.count {
            if exec[i] == 0x20 { i += 1; continue }
            var word = Word(bytes: [], quoted: exec[i] == quote)
            if word.quoted {
                i += 1
                var closed = false
                while i < exec.count {
                    let b = exec[i]
                    if b == quote { closed = true; i += 1; break }
                    if b == backslash {
                        guard i + 1 < exec.count, special.contains(exec[i + 1]) else { return nil }
                        word.bytes.append(exec[i + 1])
                        i += 2
                        continue
                    }
                    guard !special.contains(b) else { return nil }
                    word.bytes.append(b)
                    i += 1
                }
                guard closed, i == exec.count || exec[i] == 0x20 else { return nil }
            } else {
                while i < exec.count, exec[i] != 0x20 {
                    guard exec[i] != quote else { return nil }
                    word.bytes.append(exec[i])
                    i += 1
                }
            }
            out.append(word)
        }
        return out
    }

    /// The argument vectors to execute to open `files` (absolute paths or
    /// URLs; none to just start it): one, or one for each file when `Exec`
    /// takes a single one. `location` is where the entry was read from (`%k`).
    ///
    /// Nil when `Exec` is invalid by the specification (an unknown field code,
    /// two file codes, a code inside quotes, `%F`, `%U` or `%i` not standing
    /// alone, no program), a file isn't a path or URL (such a name could be
    /// taken by the program for an option), or one for `%f` or `%F`, which
    /// take file names, isn't a local file. An application with no file code
    /// is started without the files.
    package func launches(files: [String] = [], location: String = "") -> [[String]]? {
        guard files.allSatisfy(Self.isPathOrURL),
              let first = expand(files: files, location: location) else { return nil }
        guard first.takesOne, files.count > 1 else { return [first.arguments] }
        var all = [first.arguments]
        for file in files.dropFirst() {
            guard let next = expand(files: [file], location: location) else { return nil }
            all.append(next.arguments)
        }
        return all
    }

    private func expand(files: [String], location: String) -> (arguments: [String], takesOne: Bool)? {
        guard let words = Self.words(Array(exec.utf8)), let program = words.first,
              !program.bytes.isEmpty, !program.bytes.contains(UInt8(ascii: "=")),
              program.quoted || !program.bytes.contains(UInt8(ascii: "%")) else { return nil }
        var out: [String] = []
        var fileCodes = 0, takesOne = false
        for word in words {
            if word.quoted {
                // A field code in quotes is undefined: only %% is a percent.
                guard let text = Self.percentsOnly(word.bytes) else { return nil }
                out.append(text)
                continue
            }
            // The codes that expand to whole arguments of their own.
            if word.bytes.count == 2, word.bytes[0] == UInt8(ascii: "%") {
                switch word.bytes[1] {
                case UInt8(ascii: "F"):
                    fileCodes += 1
                    for file in files {
                        guard let path = Self.localPath(file) else { return nil }
                        out.append(path)
                    }
                    continue
                case UInt8(ascii: "U"):
                    fileCodes += 1
                    out += files
                    continue
                case UInt8(ascii: "i"):
                    if !icon.isEmpty { out += ["--icon", icon] }
                    continue
                default: break
                }
            }
            var text: [UInt8] = [], fromCodesOnly = true, sawCode = false
            var i = 0
            while i < word.bytes.count {
                guard word.bytes[i] == UInt8(ascii: "%") else {
                    text.append(word.bytes[i]); fromCodesOnly = false; i += 1
                    continue
                }
                guard i + 1 < word.bytes.count else { return nil }
                sawCode = true
                switch word.bytes[i + 1] {
                case UInt8(ascii: "%"): text.append(0x25); fromCodesOnly = false
                case UInt8(ascii: "f"):
                    fileCodes += 1
                    takesOne = true
                    if let file = files.first {
                        guard let path = Self.localPath(file) else { return nil }
                        text += Array(path.utf8)
                    }
                case UInt8(ascii: "u"):
                    fileCodes += 1
                    takesOne = true
                    if let file = files.first { text += Array(file.utf8) }
                case UInt8(ascii: "c"): text += Array(name.utf8)
                case UInt8(ascii: "k"): text += Array(location.utf8)
                // Deprecated: removed.
                case UInt8(ascii: "d"), UInt8(ascii: "D"), UInt8(ascii: "n"), UInt8(ascii: "N"),
                     UInt8(ascii: "v"), UInt8(ascii: "m"): break
                default: return nil
                }
                i += 2
            }
            // An argument that was only codes, and came to nothing, goes.
            if text.isEmpty, sawCode, fromCodesOnly { continue }
            out.append(String(decoding: text, as: UTF8.self))
        }
        guard fileCodes <= 1, out.first.map({ !$0.isEmpty }) == true else { return nil }
        return (out, takesOne)
    }

    /// The path a file code gives: a path as it is, or what a `file:` URL of
    /// this machine names. Nil for any other URL.
    private static func localPath(_ file: String) -> String? {
        let b = Array(file.utf8)
        if b.first == 0x2F { return file }
        guard b.count > 5, String(decoding: b[0..<5], as: UTF8.self).lowercased() == "file:" else { return nil }
        var rest = b[5...]
        if rest.starts(with: "//".utf8) {
            rest = rest.dropFirst(2)
            guard let slash = rest.firstIndex(of: 0x2F) else { return nil }
            let host = rest[rest.startIndex..<slash]
            guard host.isEmpty || host.elementsEqual("localhost".utf8) else { return nil }
            rest = rest[slash...]
        }
        guard rest.first == 0x2F, !rest.contains(UInt8(ascii: "?")), !rest.contains(UInt8(ascii: "#")) else { return nil }
        func digit(_ c: UInt8) -> UInt8? {
            switch c {
            case 0x30...0x39: c - 0x30
            case 0x41...0x46: c - 0x41 + 10
            case 0x61...0x66: c - 0x61 + 10
            default: nil
            }
        }
        var path: [UInt8] = []
        var i = rest.startIndex
        while i < rest.endIndex {
            if rest[i] == 0x25 {
                guard i + 2 < rest.endIndex, let high = digit(rest[i + 1]), let low = digit(rest[i + 2]),
                      high << 4 | low != 0 else { return nil }
                path.append(high << 4 | low)
                i += 3
            } else {
                path.append(rest[i])
                i += 1
            }
        }
        return String(validatingUTF8Bytes: path[...])
    }

    private static func percentsOnly(_ bytes: [UInt8]) -> String? {
        var out: [UInt8] = []
        var i = 0
        while i < bytes.count {
            if bytes[i] == 0x25 {
                guard i + 1 < bytes.count, bytes[i + 1] == 0x25 else { return nil }
                i += 1
            }
            out.append(bytes[i])
            i += 1
        }
        return String(decoding: out, as: UTF8.self)
    }

    /// An absolute path, or a URL with a scheme.
    private static func isPathOrURL(_ s: String) -> Bool {
        let b = Array(s.utf8)
        guard !b.contains(0) else { return false }
        if b.first == UInt8(ascii: "/") { return true }
        guard let colon = b.firstIndex(of: UInt8(ascii: ":")), colon > 0 else { return false }
        func isLetter(_ c: UInt8) -> Bool { (0x41...0x5A).contains(c) || (0x61...0x7A).contains(c) }
        return isLetter(b[0]) && b[1..<colon].allSatisfy {
            isLetter($0) || (0x30...0x39).contains($0) || $0 == 0x2B || $0 == 0x2D || $0 == 0x2E
        }
    }
}

private extension String {
    /// The text, only if `bytes` are valid UTF-8.
    init?(validatingUTF8Bytes bytes: ArraySlice<UInt8>) {
        let decoded = String(decoding: bytes, as: UTF8.self)
        guard decoded.utf8.elementsEqual(bytes) else { return nil }
        self = decoded
    }
}
