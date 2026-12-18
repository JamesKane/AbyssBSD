// SPDX-License-Identifier: BSD-2-Clause
//
// The checks on text: strict UTF-8, object paths and the specification's
// "Valid Names". All of them look at bytes.

/// What makes bytes acceptable as D-Bus strings and names.
public enum DBusText {
    /// Strict UTF-8 with no U+0000: no overlong forms, no surrogates,
    /// nothing above U+10FFFF. Noncharacters are allowed.
    public static func isValidString(_ bytes: some Collection<UInt8>) -> Bool {
        var needed = 0
        // The range of the next continuation byte, which is narrower after
        // E0, ED, F0 and F4.
        var low: UInt8 = 0x80, high: UInt8 = 0xBF
        for byte in bytes {
            if needed > 0 {
                guard byte >= low, byte <= high else { return false }
                needed -= 1
                (low, high) = (0x80, 0xBF)
                continue
            }
            switch byte {
            case 0x01...0x7F: break
            case 0xC2...0xDF: needed = 1
            case 0xE0: (needed, low) = (2, 0xA0)
            case 0xE1...0xEC, 0xEE, 0xEF: needed = 2
            case 0xED: (needed, high) = (2, 0x9F)
            case 0xF0: (needed, low) = (3, 0x90)
            case 0xF1...0xF3: needed = 3
            case 0xF4: (needed, high) = (3, 0x8F)
            default: return false
            }
        }
        return needed == 0
    }

    private static func isDigit(_ byte: UInt8) -> Bool {
        byte >= UInt8(ascii: "0") && byte <= UInt8(ascii: "9")
    }

    /// `[A-Za-z0-9_]`.
    private static func isWord(_ byte: UInt8) -> Bool {
        isDigit(byte) || byte == UInt8(ascii: "_")
            || (byte | 0x20 >= UInt8(ascii: "a") && byte | 0x20 <= UInt8(ascii: "z"))
    }

    /// `/`, or elements of `[A-Za-z0-9_]`, each after a `/`. Any length.
    public static func isValidObjectPath(_ bytes: some Collection<UInt8>) -> Bool {
        var previous: UInt8 = 0
        var count = 0
        for byte in bytes {
            if count == 0 {
                guard byte == UInt8(ascii: "/") else { return false }
            } else if byte == UInt8(ascii: "/") {
                guard previous != byte else { return false }
            } else {
                guard isWord(byte) else { return false }
            }
            previous = byte
            count += 1
        }
        return count == 1 || (count > 1 && previous != UInt8(ascii: "/"))
    }

    /// Two or more elements, none starting with a digit. Error names follow
    /// the same rules.
    public static func isValidInterfaceName(_ bytes: some Collection<UInt8>) -> Bool {
        bytes.count <= Limits.specNameLength
            && isDotted(Array(bytes)[...], hyphens: false, leadingDigits: false)
    }

    public static func isValidMemberName(_ bytes: some Collection<UInt8>) -> Bool {
        guard let first = bytes.first, bytes.count <= Limits.specNameLength, !isDigit(first) else {
            return false
        }
        return bytes.allSatisfy(isWord)
    }

    /// A well-known name, or a unique one (`:1.42`).
    public static func isValidBusName(_ bytes: some Collection<UInt8>) -> Bool {
        guard bytes.count <= Limits.specNameLength else { return false }
        let all = Array(bytes)
        if all.first == UInt8(ascii: ":") {
            return isDotted(all.dropFirst(), hyphens: true, leadingDigits: true)
        }
        return isDotted(all[...], hyphens: true, leadingDigits: false)
    }

    private static func isDotted(_ bytes: ArraySlice<UInt8>, hyphens: Bool, leadingDigits: Bool) -> Bool {
        let elements = bytes.split(separator: UInt8(ascii: "."), omittingEmptySubsequences: false)
        return elements.count >= 2 && elements.allSatisfy { element in
            guard let first = element.first, leadingDigits || !isDigit(first) else { return false }
            return element.allSatisfy { isWord($0) || (hyphens && $0 == UInt8(ascii: "-")) }
        }
    }
}
