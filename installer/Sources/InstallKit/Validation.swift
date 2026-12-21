// SPDX-License-Identifier: BSD-2-Clause
//
// The settings a plan writes into the new system's files or hands to `pw`,
// checked before any step exists (backlog I4): a bad one found by `pw` would
// be found after `gpart` had rewritten the disk.

extension Plan {
    /// The first setting that cannot be used, or nil.
    func badSetting(keymaps: Set<String>, timezones: Set<String>) -> Refusal? {
        if let why = hostnameProblem(hostname) { return .badSetting("computer name", value: hostname, why: why) }
        if let why = nameProblem(keymap, what: "keyboard layout") {
            return .badSetting("keyboard layout", value: keymap, why: why)
        }
        if !keymaps.contains(keymap) {
            return .badSetting("keyboard layout", value: keymap, why: "there is no such layout")
        }
        if let why = timezoneProblem(timezone) { return .badSetting("time zone", value: timezone, why: why) }
        if !timezones.contains(timezone) { return .badSetting("time zone", value: timezone, why: "there is no such zone") }
        if let why = loginProblem(account.login) { return .badSetting("account name", value: account.login, why: why) }
        if let why = fullNameProblem(account.fullName) {
            return .badSetting("full name", value: account.fullName, why: why)
        }
        if let why = hashProblem(account.passwordHash) {
            // Never shown: it may be a password typed in the wrong place.
            return .badSetting("password", value: "…", why: why)
        }
        switch (layout, diskPassphrase) {
        case (.encryptedZfs, nil), (.encryptedZfs, ""):
            return .badSetting("disk password", value: "…", why: "an encrypted disk needs one")
        case (.encryptedZfs, let p?) where p.utf8.count > 255 || p.contains("\n") || p.contains("\0"):
            // `geli` reads one line, and the loader takes at most 255 characters.
            return .badSetting("disk password", value: "…", why: "it must be one line of at most 255 characters")
        case (.ufs, _?), (.zfs, _?):
            return .badSetting("disk password", value: "…", why: "only an encrypted disk has one")
        default:
            return nil
        }
    }
}

/// RFC 1123: dot-separated labels of ASCII letters, digits and `-`, none
/// empty or over 63 bytes, none starting or ending with `-`; 253 bytes at
/// most. It goes into `rc.conf` between quotes, so this also keeps a quote or
/// a newline from writing lines of its own.
public func hostnameProblem(_ name: String) -> String? {
    let bytes = Array(name.utf8)
    guard !bytes.isEmpty else { return "it is empty" }
    guard bytes.count <= 253 else { return "it is longer than 253 characters" }
    for label in bytes.split(separator: UInt8(ascii: "."), omittingEmptySubsequences: false) {
        guard !label.isEmpty else { return "it has an empty part between dots" }
        guard label.count <= 63 else { return "a part between dots is longer than 63 characters" }
        guard label.allSatisfy({ isAlnum($0) || $0 == UInt8(ascii: "-") }) else {
            return "only letters, digits, - and . may be used"
        }
        guard label.first != UInt8(ascii: "-"), label.last != UInt8(ascii: "-") else {
            return "a part may not begin or end with -"
        }
    }
    return nil
}

/// A file's name, not a path: what is joined to a directory of the new system.
func nameProblem(_ name: String, what: String) -> String? {
    let bytes = Array(name.utf8)
    guard !bytes.isEmpty else { return "it is empty" }
    guard !bytes.contains(UInt8(ascii: "/")), name != ".", name != ".." else { return "it is a path, not a name" }
    guard bytes.allSatisfy({ isAlnum($0) || $0 == UInt8(ascii: ".") || $0 == UInt8(ascii: "-") || $0 == UInt8(ascii: "_") })
    else { return "only letters, digits, ., - and _ may be used" }
    return nil
}

/// A zoneinfo name (`America/Argentina/Buenos_Aires`, `Etc/GMT+5`): the
/// install copies `/usr/share/zoneinfo/<name>`, so `..` or a leading `/`
/// would copy another file to `/etc/localtime`.
func timezoneProblem(_ name: String) -> String? {
    let bytes = Array(name.utf8)
    guard !bytes.isEmpty else { return "it is empty" }
    guard bytes.first != UInt8(ascii: "/") else { return "it is a path, not a zone" }
    for part in bytes.split(separator: UInt8(ascii: "/"), omittingEmptySubsequences: false) {
        guard !part.isEmpty, part.elementsEqual(".".utf8) == false, part.elementsEqual("..".utf8) == false else {
            return "it is a path, not a zone"
        }
        guard part.allSatisfy({ isAlnum($0) || $0 == UInt8(ascii: "_") || $0 == UInt8(ascii: "-")
                                 || $0 == UInt8(ascii: "+") }) else {
            return "only letters, digits, _, -, + and / may be used"
        }
    }
    return nil
}

/// `pw`'s rule for a login name (`pw_checkname` in usr.sbin/pw/pw_user.c):
/// no `:`, `,`, white space, `+`, `-` first, characters below space or
/// above `~`, and a final `$` only; plus a backquote, which `pw` allows but a
/// shell would run, and the 16-byte limit of `MAXLOGNAME - 1`.
public func loginProblem(_ name: String) -> String? {
    let bytes = Array(name.utf8)
    guard !bytes.isEmpty else { return "it is empty" }
    guard bytes.count <= 16 else { return "it is longer than 16 characters" }
    guard bytes.first != UInt8(ascii: "-") else { return "it may not begin with -" }
    for (i, b) in bytes.enumerated() {
        if b == UInt8(ascii: "$") && i == bytes.count - 1 { continue }
        guard b > 0x20, b < 0x7F, !Array(":,+&#%^()!@~*?<>=|\\/\"'`$;[]{}".utf8).contains(b) else {
            return "it may hold only letters, digits, . - and _"
        }
    }
    guard !["root", "toor", "daemon", "operator", "bin", "tty", "kmem", "games", "news", "man", "sshd", "smmsp",
            "mailnull", "bind", "unbound", "proxy", "_pflogd", "_dhcp", "uucp", "pop", "auditdistd", "www", "ntpd",
            "_ypldap", "hast", "tests", "nobody", "_tss"].contains(name) else {
        return "the system already has an account of that name"
    }
    return nil
}

/// The GECOS field: `pw` refuses `:`, and a newline or other control
/// character would write a line of its own into `master.passwd`.
public func fullNameProblem(_ name: String) -> String? {
    guard !name.utf8.isEmpty else { return "it is empty" }
    guard !name.unicodeScalars.contains(where: { $0 == ":" || $0.value < 0x20 || $0.value == 0x7F }) else {
        return "it may not hold : or control characters"
    }
    return nil
}

/// A SHA-512 `crypt` hash: `$6$`, an optional `rounds=N$`, a salt of up to
/// 16 characters, `$`, and 86 characters of the hash alphabet.
func hashProblem(_ hash: String) -> String? {
    let parts = hash.split(separator: "$", omittingEmptySubsequences: false).map { Array($0.utf8) }
    var p = parts[...]
    guard p.count >= 4, p.removeFirst().isEmpty, p.removeFirst() == Array("6".utf8) else {
        return "it is not a SHA-512 password hash"
    }
    if p.first.map({ $0.starts(with: Array("rounds=".utf8)) }) == true { p.removeFirst() }
    guard p.count == 2, let salt = p.first, let digest = p.last, salt.count <= 16, digest.count == 86,
          (salt + digest).allSatisfy(isCryptChar) else {
        return "it is not a SHA-512 password hash"
    }
    return nil
}

func isAlnum(_ b: UInt8) -> Bool {
    (b >= UInt8(ascii: "a") && b <= UInt8(ascii: "z")) || (b >= UInt8(ascii: "A") && b <= UInt8(ascii: "Z"))
        || (b >= UInt8(ascii: "0") && b <= UInt8(ascii: "9"))
}

func isCryptChar(_ b: UInt8) -> Bool { isAlnum(b) || b == UInt8(ascii: ".") || b == UInt8(ascii: "/") }
