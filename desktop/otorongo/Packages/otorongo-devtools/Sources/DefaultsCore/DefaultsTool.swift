// SPDX-License-Identifier: BSD-2-Clause
//
// `defaults`: read and write the preference domains (ADR-0006), as Jaguar's did:
//
//   defaults read DOMAIN [KEY]            print the domain, or a key's value, in old-style plist text
//   defaults read-type DOMAIN KEY         string, integer, float, boolean, date, data, array or dictionary
//   defaults write DOMAIN KEY VALUE       VALUE is a string, or with a flag: -string -int -integer -float -bool
//                                         -date -data (hex) -array V... -array-add V... -dict K V... -dict-add K V...
//                                         (a VALUE like "(a, b)" or "{k = v;}" is the array or dictionary it spells)
//   defaults delete DOMAIN [KEY]          remove a key, or the whole domain
//   defaults domains                      the domains that have a file, on one line
//   defaults export DOMAIN (PATH | -)     the domain as an XML property list
//   defaults import DOMAIN (PATH | -)     replace the domain with a property list (XML or binary)
//
// A domain is `~/.config/<domain>.plist` (`$XDG_CONFIG_HOME`); a name with a slash is a path. Standard output is
// bytes (`Output.data`), so `export -` is exact whatever the strings hold.

import Foundation

public struct DefaultsTool {
    public struct Output {
        public var status: Int32 = 0
        public var data = Data()
        public var message = ""
    }

    public static let usage = """
        usage: defaults read DOMAIN [KEY]
               defaults read-type DOMAIN KEY
               defaults write DOMAIN KEY VALUE | -TYPE VALUE...
               defaults delete DOMAIN [KEY]
               defaults domains
               defaults export DOMAIN (PATH | -)
               defaults import DOMAIN (PATH | -)
          TYPE is string, int, integer, float, bool, boolean, date, data, array, array-add, dict or dict-add.
        """

    let store: DefaultsStore
    let standardInput: () -> Data

    public init(store: DefaultsStore, standardInput: @escaping () -> Data = { FileHandle.standardInput.readDataToEndOfFile() }) {
        self.store = store
        self.standardInput = standardInput
    }

    public func run(_ arguments: [String]) -> Output {
        var out = Output()
        do {
            try perform(arguments, into: &out)
        } catch {
            out.status = 1
            out.message = error.description
        }
        return out
    }

    private func perform(_ args: [String], into out: inout Output) throws(DefaultsError) {
        guard let command = args.first else { throw DefaultsError(Self.usage) }
        let rest = Array(args.dropFirst())
        func text(_ s: String) { out.data.append(Data((s + "\n").utf8)) }
        switch command {
        case "help", "-h", "--help":
            text(Self.usage)
        case "domains":
            guard rest.isEmpty else { throw DefaultsError(Self.usage) }
            text(store.domains().joined(separator: ", "))
        case "read":
            guard rest.count == 1 || rest.count == 2 else { throw DefaultsError(Self.usage) }
            let dict = try existing(rest[0])
            if rest.count == 1 { text(Notation.text(dict)); return }
            guard let value = dict[rest[1]] else { throw missing(rest[0], rest[1]) }
            text(Notation.text(value))
        case "read-type":
            guard rest.count == 2 else { throw DefaultsError(Self.usage) }
            guard let value = try existing(rest[0])[rest[1]] else { throw missing(rest[0], rest[1]) }
            text("Type is \(Notation.typeName(of: value))")
        case "write":
            guard rest.count >= 2 else { throw DefaultsError(Self.usage) }
            var dict = try store.load(rest[0]) ?? [:]
            if rest.count == 2, rest[1].utf8.first != UInt8(ascii: "-") {
                // `write DOMAIN '{ key = value; }'`: the whole domain.
                guard let parsed = try Notation.parse(rest[1]) as? [String: Any] else { throw DefaultsError(Self.usage) }
                try store.save(parsed, to: rest[0])
                return
            }
            guard rest.count >= 3 else { throw DefaultsError(Self.usage) }
            let key = rest[1]
            guard !key.isEmpty else { throw DefaultsError("a key cannot be empty") }
            dict[key] = try value(from: Array(rest.dropFirst(2)), existing: dict[key])
            try store.save(dict, to: rest[0])
        case "delete":
            guard rest.count == 1 || rest.count == 2 else { throw DefaultsError(Self.usage) }
            if rest.count == 1 { try store.remove(rest[0]); return }
            var dict = try existing(rest[0])
            guard dict.removeValue(forKey: rest[1]) != nil else {
                throw DefaultsError("\nDomain (\(rest[0])) not found.\nCouldn't find key \(rest[1]) in domain \(rest[0])")
            }
            try store.save(dict, to: rest[0])
        case "export":
            guard rest.count == 2 else { throw DefaultsError(Self.usage) }
            let dict = try store.load(rest[0]) ?? [:]
            let data: Data
            do { data = try PropertyListSerialization.data(fromPropertyList: dict, format: .xml, options: 0) } catch {
                throw DefaultsError("cannot export \(rest[0]): \(error)")
            }
            if rest[1] == "-" { out.data.append(data) } else { try DefaultsStore.write(data, toFile: rest[1]) }
        case "import":
            guard rest.count == 2 else { throw DefaultsError(Self.usage) }
            let data: Data
            if rest[1] == "-" { data = standardInput() } else {
                guard let d = FileManager.default.contents(atPath: rest[1]) else { throw DefaultsError("cannot read \(rest[1])") }
                data = d
            }
            try store.save(try DefaultsStore.parse(data, from: rest[1] == "-" ? "standard input" : rest[1]), to: rest[0])
        default:
            throw DefaultsError("Unrecognized command \"\(command)\"\n" + Self.usage)
        }
    }

    private func existing(_ domain: String) throws(DefaultsError) -> [String: Any] {
        guard let dict = try store.load(domain) else { throw DefaultsError("Domain \(domain) does not exist") }
        return dict
    }

    private func missing(_ domain: String, _ key: String) -> DefaultsError {
        DefaultsError("The domain/default pair of (\(domain), \(key)) does not exist")
    }

    // MARK: Values

    /// The value of `write`'s arguments after the key: `VALUE` or `-type VALUE...`.
    func value(from args: [String], existing: Any?) throws(DefaultsError) -> Any {
        guard let first = args.first else { throw DefaultsError(Self.usage) }
        guard first.utf8.first == UInt8(ascii: "-"), first.utf8.count > 1, Int(first) == nil, Double(first) == nil else {
            guard args.count == 1 else { throw DefaultsError("write takes one value without a type flag") }
            return try Notation.parse(first) ?? first
        }
        let operands = Array(args.dropFirst())
        func single() throws(DefaultsError) -> String {
            guard operands.count == 1 else { throw DefaultsError("\(first) takes one value") }
            return operands[0]
        }
        switch first {
        case "-string": return try single()
        case "-int", "-integer":
            let s = try single()
            guard let n = Int(s) else { throw DefaultsError("\"\(s)\" is not an integer") }
            return NSNumber(value: n)
        case "-float":
            let s = try single()
            guard let d = Double(s), d.isFinite else { throw DefaultsError("\"\(s)\" is not a number") }
            return NSNumber(value: d)
        case "-bool", "-boolean":
            switch try single().lowercased() {
            case "true", "yes", "1": return NSNumber(value: true)
            case "false", "no", "0": return NSNumber(value: false)
            default: throw DefaultsError("\"\(operands[0])\" is not true, false, yes or no")
            }
        case "-date":
            let s = try single()
            let f = ISO8601DateFormatter()
            guard let d = f.date(from: s) else { throw DefaultsError("\"\(s)\" is not a date like 2026-12-17T10:30:00Z") }
            return d
        case "-data":
            return try Self.data(hex: try single())
        case "-array":
            return operands.map { $0 as Any }
        case "-array-add":
            guard !operands.isEmpty else { throw DefaultsError("-array-add needs a value") }
            guard let old = existing as? [Any] ?? (existing == nil ? [] : nil) else { throw DefaultsError("the key is not an array") }
            return old + operands.map { $0 as Any }
        case "-dict", "-dict-add":
            guard operands.count % 2 == 0, first == "-dict-add" ? !operands.isEmpty : true else {
                throw DefaultsError("\(first) takes pairs of a key and a value")
            }
            var dict: [String: Any] = [:]
            if first == "-dict-add" {
                guard let old = existing as? [String: Any] ?? (existing == nil ? [:] : nil) else {
                    throw DefaultsError("the key is not a dictionary")
                }
                dict = old
            }
            var i = 0
            while i < operands.count { dict[operands[i]] = operands[i + 1]; i += 2 }
            return dict
        default:
            throw DefaultsError("Unknown type flag \"\(first)\"\n" + Self.usage)
        }
    }

    static func data(hex text: String) throws(DefaultsError) -> Data {
        var bytes: [UInt8] = [], pending: UInt8?
        func nibble(_ c: UInt8) -> UInt8? {
            switch c {
            case 0x30...0x39: return c - 0x30
            case 0x41...0x46: return c - 0x41 + 10
            case 0x61...0x66: return c - 0x61 + 10
            default: return nil
            }
        }
        for c in text.utf8 where c != 0x20 && c != 0x3C && c != 0x3E {
            guard let n = nibble(c) else { throw DefaultsError("\"\(text)\" is not hexadecimal data") }
            if let high = pending { bytes.append(high << 4 | n); pending = nil } else { pending = n }
        }
        guard pending == nil else { throw DefaultsError("\"\(text)\" has an odd number of hexadecimal digits") }
        return Data(bytes)
    }
}
