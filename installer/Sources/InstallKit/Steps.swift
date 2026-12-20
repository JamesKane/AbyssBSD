// SPDX-License-Identifier: BSD-2-Clause
//
// The steps an install runs, compiled from a plan that passed the safety
// check (docs/INSTALLER.md §5.3 to §5.5). The refusal happens in `compile`,
// so no step list exists for a plan that should not run: there is nothing a
// later bug could run anyway (ADE's lesson). The list is the guide's
// (docs/INSTALL.md), so an installed system is the one the guide makes.

/// What the installer carries (docs/INSTALLER.md §5.5), and where.
public struct Payload: Sendable, Equatable {
    /// The release image's ESP and root file system, each as a partition image.
    public var espImage: String, espBytes: UInt64
    public var rootImage: String, rootBytes: UInt64
    /// The offline package repository's configuration directory (for
    /// `pkg -R`), and the packages each desktop installs; a desktop with no
    /// entry is not carried. `none` needs none.
    public var repositories: String
    public var desktops: [Desktop: [String]]
    /// What every install gets, whatever its desktop: `doas`, the
    /// administrator's way to root.
    public var system: [String]

    public init(espImage: String, espBytes: UInt64, rootImage: String, rootBytes: UInt64, repositories: String,
                desktops: [Desktop: [String]], system: [String] = ["doas"]) {
        self.espImage = espImage; self.espBytes = espBytes; self.rootImage = rootImage; self.rootBytes = rootBytes
        self.repositories = repositories; self.desktops = desktops; self.system = system
    }
}

/// The machine as the root service finds it when the plan arrives.
public struct Machine: Sendable, Equatable {
    public var inventory: Inventory
    /// Disks the running system was started from or has mounted.
    public var mediumDisks: Set<String>
    public var keymaps: Set<String>
    public var timezones: Set<String>
    public var payload: Payload

    public init(inventory: Inventory, mediumDisks: Set<String>, keymaps: Set<String>, timezones: Set<String>,
                payload: Payload) {
        self.inventory = inventory; self.mediumDisks = mediumDisks; self.keymaps = keymaps
        self.timezones = timezones; self.payload = payload
    }
}

/// One thing to do.
public struct Step: Sendable, Equatable {
    public enum Action: Sendable, Equatable {
        /// Run a program. `input` goes to its standard input: a password
        /// hash travels there, never in an argument, which any process on
        /// the machine can read.
        case run([String], input: Secret? = nil)
        /// Write a file of the new system, replacing it.
        case write(path: String, contents: String)
        /// Add to the end of a file of the new system.
        case append(path: String, contents: String)
    }
    public var action: Action
    /// What it does, in the present tense: "create the partition table".
    public var purpose: String
    /// The first step that changes the disk is the point of no return; the
    /// window asks for its confirmation before it, and nowhere else.
    public var changesDisk: Bool

    init(_ action: Action, _ purpose: String, changesDisk: Bool = true) {
        self.action = action; self.purpose = purpose; self.changesDisk = changesDisk
    }
}

/// Text that must not be shown: kept, compared, sent, but never described.
public struct Secret: Sendable, Equatable, CustomStringConvertible {
    public let bytes: [UInt8]
    public init(_ s: String) { bytes = Array(s.utf8) }
    public var description: String { "<secret>" }
}

/// Where the new system is mounted while it is configured.
public let targetRoot = "/mnt/abyss-install"

/// The partition labels the new system's `fstab` and `CMDLINE` find it by.
public let systemLabels = (esp: "abyssefi", swap: "abyssswap", root: "abyssroot")

/// The ESP's size, as the guide makes it.
public let espMiB: UInt64 = 512
/// The least a root may be, beyond the system image.
public let minimumRootBytes: UInt64 = 8 << 30

/// The steps for `plan` on `machine`, or why there are none.
public func compile(_ plan: Plan, on machine: Machine) -> Result<[Step], Refusal> {
    let inv = machine.inventory
    let name = plan.disk.device
    guard let disk = inv.disk(name) else {
        if inv.disks.contains(where: { $0.allPartitions.contains { $0.name == name } }) {
            return .failure(.notADisk(name))
        }
        return .failure(.noSuchDisk(name, available: inv.disks.filter { $0.kind == .disk }.map(\.name)))
    }
    guard disk.kind == .disk else { return .failure(.notADisk(name)) }
    guard disk.serial == plan.disk.serial, disk.bytes == plan.disk.bytes else {
        let found = (disk.serial.isEmpty ? "without a serial number" : "serial \(disk.serial)") + ", \(disk.bytes) bytes"
        let expected = (plan.disk.serial.isEmpty ? "a disk without a serial number" : "serial \(plan.disk.serial)")
            + ", \(plan.disk.bytes) bytes"
        return .failure(.otherDisk(name, expected: expected, found: found))
    }
    if let refusal = unavailability(of: disk, on: machine) { return .failure(refusal) }
    let now = disk.allPartitions.map(ErasedPartition.init)
    guard now == plan.erase else { return .failure(.contentsChanged(name, shown: plan.erase, now: now)) }
    for other in inv.disks where other.name != name {
        for label in [systemLabels.esp, systemLabels.swap, systemLabels.root]
        where other.allPartitions.contains(where: { $0.label == label }) {
            return .failure(.labelTaken(label, on: other.name))
        }
    }
    // gpart's alignment can cost up to a MiB before each partition, and GPT
    // keeps 33 sectors at each end.
    let needs = (espMiB + plan.swapMiB + 4) << 20 + max(minimumRootBytes, machine.payload.rootBytes)
    guard disk.bytes >= needs else { return .failure(.diskTooSmall(name, has: disk.bytes, needs: needs)) }
    guard machine.payload.espBytes <= espMiB << 20 else { return .failure(.notOnMedium("an ESP that fits")) }
    if let refusal = plan.badSetting(keymaps: machine.keymaps, timezones: machine.timezones) {
        return .failure(refusal)
    }
    guard machine.payload.system.contains("doas") else { return .failure(.notOnMedium("doas")) }
    var packages = machine.payload.system
    if plan.desktop != .none {
        guard let carried = machine.payload.desktops[plan.desktop], !carried.isEmpty else {
            return .failure(.notOnMedium("the \(plan.desktop.rawValue) desktop"))
        }
        packages += carried
    }
    return .success(steps(plan, disk: disk, payload: machine.payload, packages: packages))
}

/// Why `disk` cannot be installed on whatever the plan says, or nil: it holds
/// the medium or a ZFS pool, or something holds it. The window dims such a disk
/// with this sentence (the `machine` answer), and `compile` refuses it.
public func unavailability(of disk: Disk, on machine: Machine) -> Refusal? {
    let name = disk.name
    if machine.mediumDisks.contains(name) { return .diskHoldsMedium(name) }
    if machine.inventory.poolDisks.contains(name) || disk.allPartitions.contains(where: { $0.type == "freebsd-zfs" }) {
        return .diskHoldsPool(name)
    }
    if disk.busy || disk.allPartitions.contains(where: \.busy) { return .diskInUse(name) }
    return nil
}

/// The smallest disk any plan fits on: the ESP, no swap, and the root.
public func minimumDiskBytes(_ payload: Payload) -> UInt64 {
    (espMiB + 4) << 20 + max(minimumRootBytes, payload.rootBytes)
}

/// The list for a plan known to be safe; reached only through `compile`.
private func steps(_ plan: Plan, disk: Disk, payload: Payload, packages: [String]) -> [Step] {
    let d = disk.name, dev = "/dev/\(disk.name)"
    let esp = "\(dev)p1", root = "\(dev)p3"
    let t = targetRoot
    var s: [Step] = []
    if disk.table != nil {
        s.append(Step(.run(["gpart", "destroy", "-F", d]), "erase the disk's partition table"))
    }
    s += [
        Step(.run(["gpart", "create", "-s", "gpt", d]), "create the partition table"),
        Step(.run(["gpart", "add", "-a", "1m", "-t", "efi", "-s", "\(espMiB)m", "-l", systemLabels.esp, d]),
             "add the EFI system partition"),
        Step(.run(["gpart", "add", "-a", "1m", "-t", "freebsd-swap", "-s", "\(plan.swapMiB)m", "-l", systemLabels.swap, d]),
             "add the swap partition"),
        Step(.run(["gpart", "add", "-a", "1m", "-t", "freebsd-ufs", "-l", systemLabels.root, d]),
             "add the system partition"),
        Step(.run(["dd", "if=\(payload.espImage)", "of=\(esp)", "bs=1m"]), "copy the boot loader and kernel settings"),
        Step(.run(["dd", "if=\(payload.rootImage)", "of=\(root)", "bs=1m"]), "copy the system"),
        Step(.run(["growfs", "-y", root]), "grow the system's file system to fill its partition"),
        Step(.run(["fsck_ffs", "-f", "-p", root]), "check the file system"),
        Step(.run(["tunefs", "-j", "enable", root]), "turn on the file system's journal"),
        Step(.run(["mkdir", "-p", t]), "make the mount point"),
        Step(.run(["mount", root, t]), "mount the new system"),
    ]
    // The medium's repository only: nothing is fetched (backlog I8). The
    // static pkg, since base's pkg(7) would fetch pkg itself first.
    s.append(Step(.run(["pkg-static", "-r", t, "-R", payload.repositories, "install", "-y"] + packages),
                  plan.desktop == .none ? "install the system's packages"
                      : "install the \(plan.desktop.rawValue) desktop"))
    let hash = Secret(plan.account.passwordHash + "\n")
    let a = plan.account
    s += [
        Step(.run(["pw", "-R", t, "useradd", "-n", a.login, "-c", a.fullName, "-m", "-G", "wheel,operator,video",
                   "-s", "/bin/sh", "-H", "0"], input: hash), "add the account \(a.login)"),
        // No root login, as Jaguar had none: the administrator becomes root
        // with doas and their own password (INSTALLER.md decision 9).
        Step(.run(["pw", "-R", t, "usermod", "root", "-h", "-"]), "lock the root account"),
        Step(.write(path: "\(t)/usr/local/etc/doas.conf", contents: "permit :wheel\n"),
             "let administrators act as root with doas"),
    ]
    var rc = ["hostname=\(plan.hostname)", "keymap=\(plan.keymap)", "ifconfig_DEFAULT=DHCP", "dumpdev=AUTO"]
    switch plan.desktop {
    case .otorongo:
        // The session is the account's: its login window, on VT 9.
        rc += ["seatd_enable=YES", "otorongo_session_enable=YES", "otorongo_session_user=\(plan.account.login)",
               "otorongo_settings_helper_enable=YES", "otorongo_authd_enable=YES"]
    case .sway:
        rc += ["seatd_enable=YES"]
    case .none:
        break
    }
    s += [
        Step(.run(["sysrc", "-f", "\(t)/etc/rc.conf"] + rc), "write the system's settings"),
        Step(.run(["cp", "\(t)/usr/share/zoneinfo/\(plan.timezone)", "\(t)/etc/localtime"]), "set the time zone"),
        Step(.write(path: "\(t)/var/db/zoneinfo", contents: plan.timezone + "\n"), "record the time zone's name"),
        Step(.append(path: "\(t)/etc/fstab", contents: "/dev/gpt/\(systemLabels.swap)\tnone\tswap\tsw\t0\t0\n"),
             "use the swap partition"),
        Step(.run(["umount", t]), "unmount the new system"),
    ]
    return s
}

/// The step list as text, one step a line, for `--dry-run` and the golden
/// tests: arguments quoted where a space or quote would blur them, and a
/// secret named, never shown.
public func render(_ steps: [Step]) -> String {
    steps.enumerated().map { i, step in
        let what: String
        switch step.action {
        case .run(let argv, let input):
            what = argv.map(quoted).joined(separator: " ") + (input == nil ? "" : " < (password hash)")
        case .write(let path, let contents):
            what = "write \(quoted(path)): \(quoted(contents))"
        case .append(let path, let contents):
            what = "append \(quoted(path)): \(quoted(contents))"
        }
        return "\(i + 1). \(step.purpose)\n   \(what)"
    }.joined(separator: "\n") + "\n"
}

func quoted(_ s: String) -> String {
    let plain = !s.isEmpty && s.utf8.allSatisfy { isAlnum($0) || Array("-_./=:,+@%".utf8).contains($0) }
    if plain { return s }
    return "'" + shown(s).replacingOccurrences(of: "'", with: "'\\''") + "'"
}

extension String {
    func replacingOccurrences(of target: String, with replacement: String) -> String {
        guard !target.isEmpty else { return self }
        var out = "", rest = Substring(self)
        while let r = rest.range(of: target) {
            out += rest[..<r.lowerBound] + replacement
            rest = rest[r.upperBound...]
        }
        return out + rest
    }
}

extension Substring {
    func range(of target: String) -> Range<Index>? {
        let t = Array(target.utf8)
        var i = startIndex
        while i < endIndex {
            if self[i...].utf8.starts(with: t) { return i..<utf8.index(i, offsetBy: t.count) }
            i = index(after: i)
        }
        return nil
    }
}
