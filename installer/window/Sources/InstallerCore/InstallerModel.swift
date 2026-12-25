// SPDX-License-Identifier: BSD-2-Clause
//
// The Installer's steps and what the person has chosen (docs/system/installer.md
// §4.6), with no window: which step is showing, what each needs before
// Continue, and the plan they make. The window draws this; the tests run it.

import CInstallerCrypt
import InstallKit

/// One step of Jaguar's Installer, in order.
public enum Pane: Int, CaseIterable, Sendable {
    case introduction, readMe, license, destination, installationType, account, installing, finishUp

    /// The step list's label.
    public var label: String {
        switch self {
        case .introduction: "Introduction"
        case .readMe: "Read Me"
        case .license: "License"
        case .destination: "Select Destination"
        case .installationType: "Installation Type"
        case .account: "Your Account"
        case .installing: "Installing"
        case .finishUp: "Finish Up"
        }
    }

    /// The title above the step's box.
    public var heading: String {
        switch self {
        case .introduction: "Welcome to the AbyssBSD Installer"
        case .readMe: "Important Information"
        case .license: "Software License Agreement"
        case .destination: "Select a Destination"
        case .installationType: "Installation Type"
        case .account: "Create Your Account"
        case .installing: "Install Software"
        case .finishUp: "Finish Up"
        }
    }
}

/// How the install went, for Installing and Finish Up.
public enum Progress: Sendable, Equatable {
    case notStarted
    /// Step `index` of `count` is running.
    case running(index: Int, count: Int, purpose: String)
    case done(device: String)
    /// Refused, failed, or the service could not be reached: what to tell the person.
    case stopped(String)

    /// The bar's fill, 0 to 1.
    public var fraction: Double {
        switch self {
        case .notStarted, .stopped: 0
        case .running(let i, let n, _): n > 0 ? Double(i) / Double(n) : 0
        case .done: 1
        }
    }
}

/// Everything the person has said, and where they are.
public struct InstallerModel: Sendable {
    public var pane: Pane = .introduction
    public var facts: MachineFacts?
    public var agreed = false
    /// The chosen disk's index in `facts.disks`.
    public var disk: Int?
    public var desktop: Desktop = .otorongo
    public var layout: Layout = .ufs
    public var fullName = ""
    /// Empty until the person types one; `login` then follows the full name.
    public var shortName = ""
    public var password = ""
    public var verify = ""
    public var hostname = "abyss"
    public var timezone = "UTC"
    /// Whether the hardware clock keeps UTC. Off, as tzsetup(8) advises when
    /// unsure: a computer that also starts Windows keeps local time.
    public var clockIsUTC = false
    public var keymap = "us"
    public var swapMiB: UInt64 = 2048
    public var progress: Progress = .notStarted
    /// A refusal from `check`, shown on Installation Type.
    public var refusal: String?

    public init() {}

    /// The facts arrived: the desktop and settings the medium offers.
    public mutating func received(_ f: MachineFacts) {
        facts = f
        if !f.desktops.contains(desktop) { desktop = f.desktops.first ?? .none }
        if !f.timezones.contains(timezone), let first = f.timezones.first { timezone = first }
        if !f.keymaps.contains(keymap), let first = f.keymaps.first { keymap = first }
        if let d = disk, d >= f.disks.count || f.disks[d].unavailable != nil { disk = nil }
    }

    /// The short name Jaguar suggested: the full name in lower case, letters and
    /// digits only, at most 16 bytes (`pw`'s limit), starting with a letter.
    public static func suggestedLogin(_ fullName: String) -> String {
        var out = ""
        for u in fullName.lowercased().unicodeScalars where u.isASCII && (u.properties.isAlphabetic || ("0"..."9").contains(u)) {
            if out.isEmpty, ("0"..."9").contains(u) { continue }
            out.unicodeScalars.append(u)
            if out.utf8.count == 16 { break }
        }
        return out
    }

    /// The account's login: what was typed, or the suggestion.
    public var login: String { shortName.isEmpty ? Self.suggestedLogin(fullName) : shortName }

    /// The chosen disk's facts.
    public var chosenDisk: DiskFacts? {
        guard let d = disk, let f = facts, d < f.disks.count else { return nil }
        return f.disks[d]
    }

    /// What Continue on this step waits for, in a sentence; nil when it may go on.
    public func needs(_ p: Pane) -> String? {
        switch p {
        case .introduction, .readMe: return nil
        case .license: return agreed ? nil : "You must agree to the license to install."
        case .destination:
            guard facts != nil else { return "The installer is still looking at this computer's disks." }
            guard let d = chosenDisk else { return "Choose the disk to install AbyssBSD on." }
            return d.unavailable
        case .installationType: return refusal
        case .account:
            if let why = fullNameProblem(fullName) { return "The name cannot be used: \(why)." }
            if fullName.isEmpty { return "Type your name." }
            if let why = loginProblem(login) { return "The short name \"\(login)\" cannot be used: \(why)." }
            if password.isEmpty { return "Type a password." }
            if password != verify { return "The passwords are not the same; type them again." }
            if let why = hostnameProblem(hostname) { return "The computer name cannot be used: \(why)." }
            return nil
        case .installing:
            if case .done = progress { return nil }
            return "The software is being installed."
        case .finishUp: return nil
        }
    }

    /// Whether Go Back is offered: not once the install has started.
    public var canGoBack: Bool {
        pane != .introduction && pane.rawValue < Pane.installing.rawValue
    }

    /// What the chosen disk holds, as the person is told before it is erased (B6).
    public var erasureNotice: String? {
        guard let d = chosenDisk else { return nil }
        if let why = d.unavailable { return why }
        let size = Self.size(d.bytes)
        guard !d.contents.isEmpty else {
            return "AbyssBSD will be installed on \(d.device) (\(size)), which is empty."
        }
        let parts = d.contents.map { p in
            "partition \(p.index), \(p.type)" + (p.label.map { " \"\($0)\"" } ?? "")
                + (p.pool.map { " (ZFS pool \($0))" } ?? "")
        }
        return "Everything on \(d.device) (\(size)) will be erased: \(parts.joined(separator: "; "))."
    }

    /// A size as Jaguar showed it: "16 GB", "931.5 GB", "512 MB".
    public static func size(_ bytes: UInt64) -> String {
        let gb = Double(bytes) / 1_073_741_824
        if gb >= 1 {
            let tenths = (gb * 10).rounded() / 10
            return tenths == tenths.rounded() ? "\(Int(tenths)) GB" : "\(tenths) GB"
        }
        return "\(bytes >> 20) MB"
    }

    /// The plan for what was chosen, with the password's hash; nil until every
    /// step before Installing is satisfied.
    public func plan(salt: String = randomSalt()) -> Plan? {
        guard let d = chosenDisk, d.unavailable == nil,
              Pane.allCases.prefix(while: { $0 != .installing }).allSatisfy({ $0 == .installationType || needs($0) == nil }),
              let hash = Self.hash(password, salt: salt) else { return nil }
        return Plan(disk: DiskChoice(device: d.device, serial: d.serial, bytes: d.bytes), erase: d.contents,
                    layout: layout, swapMiB: swapMiB, hostname: hostname, keymap: keymap, timezone: timezone,
                    account: Account(login: login, fullName: fullName, passwordHash: hash), desktop: desktop,
                    // The encrypted disk's passphrase is the password itself (docs/system/installer.md §2.4).
                    diskPassphrase: layout == .encryptedZfs ? password : nil,
                    hardwareClock: clockIsUTC ? .utc : .local)
    }

    /// SHA-512 `crypt` of a password (`$6$salt$…`); the password is not kept.
    public static func hash(_ password: String, salt: String) -> String? {
        var out = [CChar](repeating: 0, count: 256)
        let ok = unsafe out.withUnsafeMutableBufferPointer { buf in
            unsafe installer_crypt(password, "$6$" + salt, buf.baseAddress, buf.count)
        }
        guard ok == 0 else { return nil }
        return String(decoding: out.prefix { $0 != 0 }.map { UInt8(bitPattern: $0) }, as: UTF8.self)
    }

    /// Sixteen salt characters from `crypt`'s alphabet.
    public static func randomSalt() -> String {
        let alphabet = Array("./0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz")
        var g = SystemRandomNumberGenerator()
        return String((0..<16).map { _ in alphabet[Int(g.next(upperBound: UInt64(alphabet.count)))] })
    }
}
