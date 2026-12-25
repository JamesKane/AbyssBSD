// SPDX-License-Identifier: BSD-2-Clause
//
// One install, as a value (docs/system/installer.md §4.2). The window builds it, the
// root service checks it against the machine as the machine is when it runs,
// and only then is there a list of steps.

/// The disk to install on, as the person chose it: by name, and by what
/// identifies the device, so a renumbered or swapped disk is not written.
public struct DiskChoice: Sendable, Equatable, Codable {
    public var device: String
    public var serial: String
    public var bytes: UInt64
    public init(device: String, serial: String, bytes: UInt64) {
        self.device = device; self.serial = serial; self.bytes = bytes
    }
}

/// A partition the person was told would be erased.
public struct ErasedPartition: Sendable, Equatable, Codable {
    public var index: Int
    public var type: String
    public var label: String?
    /// The exported ZFS pool it holds, named to the person, who loses it.
    public var pool: String?
    public init(index: Int, type: String, label: String? = nil, pool: String? = nil) {
        self.index = index; self.type = type; self.label = label; self.pool = pool
    }
    public init(_ p: Partition) { self.init(index: p.index, type: p.type, label: p.label, pool: p.pool) }

    /// As a refusal or the window names it: `p7 freebsd-zfs "abyssroot" (ZFS pool zroot)`.
    public var shown: String {
        "p\(index) \(type)" + (label.map { " \"\($0)\"" } ?? "") + (pool.map { " (ZFS pool \($0))" } ?? "")
    }
}

public enum Layout: String, Sendable, Equatable, Codable, CaseIterable {
    case ufs, zfs
    /// The ZFS layout on GELI, unlocked at boot with the owner's password (§2.4).
    case encryptedZfs = "encrypted-zfs"

    /// Whether the system is a ZFS pool.
    public var isZFS: Bool { self != .ufs }
}

/// What the computer's hardware clock keeps, as tzsetup(8) asks: UTC, or
/// local time (`/etc/wall_cmos_clock`), which a computer that also starts
/// Windows keeps.
public enum HardwareClock: String, Sendable, Equatable, Codable, CaseIterable { case utc, local }

/// The desktop the installed system starts (ruling Q5).
public enum Desktop: String, Sendable, Equatable, Codable, CaseIterable { case otorongo, sway, none }

/// The administrator.
public struct Account: Sendable, Equatable, Codable {
    public var login: String
    public var fullName: String
    /// SHA-512 `crypt` of the password (`$6$salt$hash`). The plan never holds
    /// the password itself.
    public var passwordHash: String
    public init(login: String, fullName: String, passwordHash: String) {
        self.login = login; self.fullName = fullName; self.passwordHash = passwordHash
    }
}

public struct Plan: Sendable, Equatable, Codable {
    public var disk: DiskChoice
    /// What is on the disk now, as the person was shown it; empty for a disk
    /// with no partition table. With `partitionsOnly`, only the partitions
    /// the new system replaces.
    public var erase: [ErasedPartition]
    /// Replace only the partitions `erase` names, which lie side by side on a
    /// GPT disk, and keep every other partition as it is: an install beside
    /// other systems. Absent or false: the whole disk is erased.
    public var partitionsOnly: Bool?
    public var layout: Layout
    public var swapMiB: UInt64
    public var hostname: String
    /// A keymap's file name in `/usr/share/vt/keymaps`, without `.kbd`.
    public var keymap: String
    /// A zoneinfo name.
    public var timezone: String
    /// Absent: UTC, as `tzsetup -s` leaves it when it does not ask.
    public var hardwareClock: HardwareClock?
    public var account: Account
    public var desktop: Desktop
    /// The encrypted layout's passphrase: the owner's password itself (§2.4), which GELI needs as
    /// typed. Only that layout's plans carry it; it goes to `geli` on standard input and nowhere else.
    public var diskPassphrase: String?

    public init(disk: DiskChoice, erase: [ErasedPartition], layout: Layout = .ufs, swapMiB: UInt64, hostname: String,
                keymap: String, timezone: String, account: Account, desktop: Desktop, diskPassphrase: String? = nil,
                partitionsOnly: Bool? = nil, hardwareClock: HardwareClock? = nil) {
        self.disk = disk; self.erase = erase; self.partitionsOnly = partitionsOnly; self.layout = layout
        self.swapMiB = swapMiB; self.hostname = hostname; self.keymap = keymap; self.timezone = timezone
        self.hardwareClock = hardwareClock
        self.account = account; self.desktop = desktop; self.diskPassphrase = diskPassphrase
    }
}

/// Why a plan was refused. Each says what is wrong in a sentence a person can
/// act on.
public enum Refusal: Error, Sendable, Equatable, CustomStringConvertible {
    case noSuchDisk(String, available: [String])
    case notADisk(String)
    case otherDisk(String, expected: String, found: String)
    case diskInUse(String)
    case diskHoldsMedium(String)
    case diskHoldsPool(String)
    /// A `freebsd-zfs` partition it would erase, when the exported pools could not be read.
    case poolsUnread(String)
    case contentsChanged(String, shown: [ErasedPartition], now: [ErasedPartition])
    case diskTooSmall(String, has: UInt64, needs: UInt64)
    /// Partitions only: the partitions to replace hold too little.
    case spaceTooSmall(String, has: UInt64, needs: UInt64)
    case labelTaken(String, on: String)
    /// The partitions to replace are not one stretch of the disk: `between` lies among them.
    case notSideBySide(String, between: ErasedPartition)
    /// Partitions only, on a disk whose table cannot be kept as it is.
    case noTableToKeep(String)
    case badSetting(String, value: String, why: String)
    case notOnMedium(String)
    case machineUnreadable(String)

    public var description: String {
        switch self {
        case .noSuchDisk(let d, let available):
            return "There is no disk \(d)" + (available.isEmpty ? "." : "; the disks are \(available.joined(separator: ", ")).")
        case .notADisk(let d):
            return "\(d) is not a disk to install on (a partition, or a memory disk)."
        case .otherDisk(let d, let expected, let found):
            return "\(d) is not the disk that was chosen: \(expected) was, and \(d) is now \(found). Choose the disk again."
        case .diskInUse(let d):
            return "\(d) is in use (mounted, swap, or held by another program). Stop using it, then install."
        case .diskHoldsMedium(let d):
            return "\(d) holds the system that is running this installer."
        case .diskHoldsPool(let d):
            return "\(d) is part of a ZFS pool that is in use. Destroy or export the pool first."
        case .poolsUnread(let d):
            return "\(d) has a ZFS partition, and the installer could not read which pool it holds (zpool import)."
        case .contentsChanged(let d, let shown, let now):
            func list(_ ps: [ErasedPartition]) -> String {
                ps.isEmpty ? "nothing" : ps.map(\.shown).joined(separator: ", ")
            }
            return "\(d) does not hold what was shown to be erased (\(list(shown))); it holds \(list(now)). "
                + "Choose the disk again to see what would be lost."
        case .diskTooSmall(let d, let has, let needs):
            return "\(d) is too small: it has \(mib(has)) MiB, and the install needs \(mib(needs)) MiB."
        case .spaceTooSmall(let d, let has, let needs):
            return "The partitions to replace on \(d) hold \(mib(has)) MiB, and the install needs \(mib(needs)) MiB."
        case .labelTaken(let label, let other):
            return "\(other) already has a partition labelled \(label), which the new system's "
                + "partitions are found by. Relabel or remove that partition first."
        case .notSideBySide(let d, let p):
            return "The partitions to replace on \(d) are not side by side: \(p.shown)"
                + " lies between them, and would be kept. "
                + "Choose partitions next to each other."
        case .noTableToKeep(let d):
            return "\(d) has no GPT partition table whose other partitions could be kept. Erase the whole disk instead."
        case .badSetting(let what, let value, let why):
            return "The \(what) \"\(shown(value))\" cannot be used: \(why)."
        case .notOnMedium(let what):
            return "This installer does not carry \(what)."
        case .machineUnreadable(let why):
            return "The installer cannot read this computer's disks: \(why)."
        }
    }
}

func mib(_ bytes: UInt64) -> UInt64 { bytes >> 20 }

/// A value as a refusal shows it: control characters seen, not acted on.
func shown(_ s: String) -> String {
    var out = ""
    for u in s.unicodeScalars {
        switch u {
        case "\n": out += "\\n"
        case "\r": out += "\\r"
        case "\t": out += "\\t"
        case "\\": out += "\\\\"
        default: out += u.value < 0x20 || u.value == 0x7F ? "\\u{\(String(u.value, radix: 16))}" : String(u)
        }
    }
    return out
}
