// SPDX-License-Identifier: BSD-2-Clause
//
// The steps an install runs, compiled from a plan that passed the safety
// check (docs/system/installer.md §4.3 to §4.5). The refusal happens in `compile`,
// so no step list exists for a plan that should not run: there is nothing a
// later bug could run anyway (ADE's lesson). The list is the guide's
// (docs/system/installing.md), so an installed system is the one the guide makes.

/// What the installer carries (docs/system/installer.md §4.5), and where.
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
    /// The layouts its system can be installed in: UFS always; ZFS when the
    /// system carries the module (the medium's `layouts` file says so).
    public var layouts: [Layout]
    /// The firmware packages it carries (the medium's `firmware` file): those
    /// for the GPUs the kernel drives.
    public var firmware: [String]

    public init(espImage: String, espBytes: UInt64, rootImage: String, rootBytes: UInt64, repositories: String,
                desktops: [Desktop: [String]], system: [String] = ["doas"], layouts: [Layout] = [.ufs],
                firmware: [String] = []) {
        self.espImage = espImage; self.espBytes = espBytes; self.rootImage = rootImage; self.rootBytes = rootBytes
        self.repositories = repositories; self.desktops = desktops; self.system = system; self.layouts = layouts
        self.firmware = firmware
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
    /// The firmware packages fwget(8) names for this machine's devices.
    public var firmware: [String]

    public init(inventory: Inventory, mediumDisks: Set<String>, keymaps: Set<String>, timezones: Set<String>,
                payload: Payload, firmware: [String] = []) {
        self.inventory = inventory; self.mediumDisks = mediumDisks; self.keymaps = keymaps
        self.timezones = timezones; self.payload = payload; self.firmware = firmware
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
    /// Its failure is no failure of the install, as `bsdinstall` runs some
    /// steps with `f_eval_catch -d`: clearing ZFS labels from a partition that
    /// has none fails.
    public var failureIgnored: Bool

    init(_ action: Action, _ purpose: String, changesDisk: Bool = true, failureIgnored: Bool = false) {
        self.action = action; self.purpose = purpose; self.changesDisk = changesDisk
        self.failureIgnored = failureIgnored
    }
}

/// Text that must not be shown: kept, compared, sent, but never described.
public struct Secret: Sendable, Equatable, CustomStringConvertible {
    public let bytes: [UInt8]
    /// What it is, as a dry run names it: never its value.
    public let name: String
    public init(_ s: String, name: String = "password hash") { bytes = Array(s.utf8); self.name = name }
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
    // What the install takes: the whole disk, or (partitions only) the ones the plan names, side by side.
    let replaced: [Partition]
    if plan.partitionsOnly == true {
        guard let table = disk.table, table.scheme == "GPT", disk.nested.isEmpty, !plan.erase.isEmpty else {
            return .failure(.noTableToKeep(name))
        }
        var found: [Partition] = []
        for e in plan.erase {
            guard let p = table.partitions.first(where: { $0.index == e.index }), ErasedPartition(p) == e,
                  !found.contains(where: { $0.index == e.index }) else {
                let now = plan.erase.compactMap { e in table.partitions.first { $0.index == e.index } }
                return .failure(.contentsChanged(name, shown: plan.erase, now: now.map(ErasedPartition.init)))
            }
            found.append(p)
        }
        replaced = found.sorted { $0.start < $1.start }
        let lo = replaced[0].start, hi = replaced[replaced.count - 1].end
        if let between = table.partitions.first(where: { p in
            !found.contains { $0.index == p.index } && p.start >= lo && p.start <= hi
        }) {
            return .failure(.notSideBySide(name, between: ErasedPartition(between)))
        }
        if let refusal = unavailability(of: disk, on: machine, replacing: replaced) { return .failure(refusal) }
    } else {
        if let refusal = unavailability(of: disk, on: machine) { return .failure(refusal) }
        let now = disk.allPartitions.map(ErasedPartition.init)
        guard now == plan.erase else { return .failure(.contentsChanged(name, shown: plan.erase, now: now)) }
        replaced = disk.allPartitions
    }
    // The labels the new system is found by are its own: on no other disk, and on no partition this one keeps.
    for other in inv.disks {
        for label in [systemLabels.esp, systemLabels.swap, systemLabels.root]
        where other.allPartitions.contains(where: { p in
            p.label == label && (other.name != name || !replaced.contains { $0.index == p.index })
        }) {
            return .failure(.labelTaken(label, on: other.name))
        }
    }
    // gpart's alignment can cost up to a MiB before each partition, and GPT
    // keeps 33 sectors at each end.
    let rootNeeds = max(minimumRootBytes, machine.payload.rootBytes)
    let space: Space
    if plan.partitionsOnly == true {
        let sector = disk.sectorBytes == 0 ? 512 : disk.sectorBytes
        let first = replaced[0], last = replaced[replaced.count - 1]
        // An ESP among them, first, is kept where it is and rewritten: its partition GUID, which the
        // firmware's boot entry names, stays the same.
        let esp = first.type == "efi" && first.bytes >= machine.payload.espBytes ? first : nil
        let has = (last.end - first.start + 1) * sector
        let needs = (esp?.bytes ?? espMiB << 20) + (plan.swapMiB + 4) << 20 + rootNeeds
        guard has >= needs else { return .failure(.spaceTooSmall(name, has: has, needs: needs)) }
        space = .partitions(replaced, keptESP: esp, sector: sector,
                            kept: Set(disk.allPartitions.map(\.index)).subtracting(replaced.map(\.index)))
    } else {
        let needs = (espMiB + plan.swapMiB + 4) << 20 + rootNeeds
        guard disk.bytes >= needs else { return .failure(.diskTooSmall(name, has: disk.bytes, needs: needs)) }
        space = .wholeDisk
    }
    if space.keptESP == nil {
        guard machine.payload.espBytes <= espMiB << 20 else { return .failure(.notOnMedium("an ESP that fits")) }
    }
    if let refusal = plan.badSetting(keymaps: machine.keymaps, timezones: machine.timezones) {
        return .failure(refusal)
    }
    guard machine.payload.system.contains("doas") else { return .failure(.notOnMedium("doas")) }
    guard machine.payload.layouts.contains(plan.layout) else {
        return .failure(.notOnMedium("the \(plan.layout.rawValue) layout"))
    }
    var packages = machine.payload.system
    if plan.desktop != .none {
        guard let carried = machine.payload.desktops[plan.desktop], !carried.isEmpty else {
            return .failure(.notOnMedium("the \(plan.desktop.rawValue) desktop"))
        }
        packages += carried
    }
    // bsdinstall's firmware step: what fwget names for the machine, of what the medium carries.
    let firmware = machine.firmware.filter(machine.payload.firmware.contains)
    return .success(steps(plan, disk: disk, space: space, payload: machine.payload, packages: packages,
                          firmware: firmware))
}

/// Where the new system goes.
private enum Space {
    case wholeDisk
    /// In place of these partitions (by place on the disk), keeping the others (by index), and an ESP
    /// among them kept as it is.
    case partitions([Partition], keptESP: Partition?, sector: UInt64, kept: Set<Int>)

    var keptESP: Partition? {
        if case .partitions(_, let esp, _, _) = self { return esp }
        return nil
    }
}

/// Why `disk` cannot be installed on whatever the plan says, or nil: it holds
/// the medium or an imported ZFS pool, or something holds it. The window dims
/// such a disk with this sentence (the `machine` answer), and `compile` refuses it.
/// With `replacing`, only those partitions are lost, so only they must be free
/// and in no pool; the disk's other partitions may be in use.
/// An exported pool's partition may be erased, as any other partition holding
/// data may: the person is shown the pool's name with it (`ErasedPartition.pool`),
/// and a plan that did not name it is refused as showing other contents. While
/// the exported pools are unread, a `freebsd-zfs` partition may hold any, so it
/// is refused.
public func unavailability(of disk: Disk, on machine: Machine, replacing: [Partition]? = nil) -> Refusal? {
    let name = disk.name
    let inv = machine.inventory
    if machine.mediumDisks.contains(name) { return .diskHoldsMedium(name) }
    let lost = replacing ?? disk.allPartitions
    if (replacing == nil && inv.poolDisks.contains(name)) || lost.contains(where: { inv.poolPartitions.contains($0.name) }) {
        return .diskHoldsPool(name)
    }
    if !inv.exportedPoolsRead && lost.contains(where: { $0.type == "freebsd-zfs" }) { return .poolsUnread(name) }
    if (replacing == nil && disk.busy) || lost.contains(where: \.busy) { return .diskInUse(name) }
    return nil
}

/// The smallest disk any plan fits on: the ESP, no swap, and the root.
public func minimumDiskBytes(_ payload: Payload) -> UInt64 {
    (espMiB + 4) << 20 + max(minimumRootBytes, payload.rootBytes)
}

/// The list for a plan known to be safe; reached only through `compile`.
private func steps(_ plan: Plan, disk: Disk, space: Space, payload: Payload, packages: [String],
                   firmware: [String]) -> [Step] {
    let d = disk.name, dev = "/dev/\(disk.name)"
    let rootType = plan.layout.isZFS ? "freebsd-zfs" : "freebsd-ufs"
    let t = targetRoot
    var s: [Step] = []
    let esp: String, root: String
    switch space {
    case .wholeDisk:
        esp = "\(dev)p1"; root = "\(dev)p3"
        if disk.table != nil {
            s.append(Step(.run(["gpart", "destroy", "-F", d]), "erase the disk's partition table"))
        }
        s += [
            Step(.run(["gpart", "create", "-s", "gpt", d]), "create the partition table"),
            Step(.run(["gpart", "add", "-a", "1m", "-t", "efi", "-s", "\(espMiB)m", "-l", systemLabels.esp, d]),
                 "add the EFI system partition"),
            Step(.run(["gpart", "add", "-a", "1m", "-t", "freebsd-swap", "-s", "\(plan.swapMiB)m", "-l", systemLabels.swap, d]),
                 "add the swap partition"),
            Step(.run(["gpart", "add", "-a", "1m", "-t", rootType, "-l", systemLabels.root, d]),
                 "add the system partition"),
        ]
        s += clearLabels(["\(dev)p2", "\(dev)p3"], payload: payload)
    case .partitions(let replaced, let keptESP, let sector, let kept):
        // Each new partition at a place and index of its own, so gpart puts none in another free stretch.
        // The places are aligned here, and no `-a` is given: with `-a`, gpart(8) takes the free stretch
        // at or after `-b` that fits the size best, which may be another one (`gpart_autofill`).
        let align = max(1, (1 << 20) / sector)
        func aligned(_ lba: UInt64) -> UInt64 { (lba + align - 1) / align * align }
        var used = kept
        if let e = keptESP { used.insert(e.index) }
        func nextIndex() -> Int {
            var i = 1
            while used.contains(i) { i += 1 }
            used.insert(i)
            return i
        }
        for p in replaced where p.index != keptESP?.index {
            s.append(Step(.run(["gpart", "delete", "-i", "\(p.index)", d]),
                          "remove p\(p.index) \(p.type)" + (p.label.map { " \"\($0)\"" } ?? "")))
        }
        let espIndex: Int
        var next: UInt64
        if let e = keptESP {
            espIndex = e.index
            next = aligned(e.end + 1)
            if e.label != systemLabels.esp {
                s.append(Step(.run(["gpart", "modify", "-i", "\(e.index)", "-l", systemLabels.esp, d]),
                              "label the EFI system partition"))
            }
        } else {
            espIndex = nextIndex()
            let b = aligned(replaced[0].start)
            s.append(Step(.run(["gpart", "add", "-b", "\(b)", "-t", "efi", "-s", "\(espMiB)m",
                                "-l", systemLabels.esp, "-i", "\(espIndex)", d]), "add the EFI system partition"))
            next = b + (espMiB << 20) / sector
        }
        let swapIndex = nextIndex(), rootIndex = nextIndex()
        s += [
            Step(.run(["gpart", "add", "-b", "\(next)", "-t", "freebsd-swap", "-s", "\(plan.swapMiB)m",
                       "-l", systemLabels.swap, "-i", "\(swapIndex)", d]), "add the swap partition"),
            // No size: the rest of the free stretch.
            Step(.run(["gpart", "add", "-b", "\(aligned(next + (plan.swapMiB << 20) / sector))",
                       "-t", rootType, "-l", systemLabels.root, "-i", "\(rootIndex)", d]), "add the system partition"),
        ]
        esp = "\(dev)p\(espIndex)"; root = "\(dev)p\(rootIndex)"
        s += clearLabels(["\(dev)p\(swapIndex)", root], payload: payload)
    }
    s.append(Step(.run(["dd", "if=\(payload.espImage)", "of=\(esp)", "bs=1m"]), "copy the boot loader and kernel settings"))
    // The loader boots the root its command line names, as FreeBSD's boots a configured `rootdev`:
    // without it, it takes the first system on the disk, which may be another FreeBSD's.
    let rootDevice = plan.layout == .ufs ? "ufs:/dev/gpt/\(systemLabels.root)" : "zfs:\(zfsPool)/ROOT/default"
    // On the new system's mount point, before the system is there: the medium's root is read-only, and it has
    // that directory already.
    s += [
        Step(.run(["mkdir", "-p", t]), "make the mount point"),
        Step(.run(["mount", "-t", "msdosfs", esp, t]), "mount the boot partition"),
        Step(.append(path: "\(t)/EFI/ABYSS/CMDLINE", contents: " vfs.root.mountfrom=\(rootDevice)\n"),
             "name the system the boot loader starts"),
        Step(.run(["umount", t]), "unmount the boot partition"),
    ]
    switch plan.layout {
    case .ufs:
        s += [
            Step(.run(["dd", "if=\(payload.rootImage)", "of=\(root)", "bs=1m"]), "copy the system"),
            Step(.run(["growfs", "-y", root]), "grow the system's file system to fill its partition"),
            Step(.run(["fsck_ffs", "-f", "-p", root]), "check the file system"),
            Step(.run(["tunefs", "-j", "enable", root]), "turn on the file system's journal"),
            Step(.run(["mkdir", "-p", t]), "make the mount point"),
            Step(.run(["mount", root, t]), "mount the new system"),
        ]
    case .zfs:
        s += zfsSystem(payload: payload, vdev: "/dev/gpt/\(systemLabels.root)")
    case .encryptedZfs:
        // `bsdinstall`'s encrypted ZFS: GELI marked for boot (`-b`) and for the loader (`-g`),
        // AES-XTS with 256-bit keys on 4 KiB sectors, the passphrase on standard input (`-J -`).
        // No metadata backup file: the live medium's `/var` is in memory.
        let pass = Secret((plan.diskPassphrase ?? "") + "\n", name: "disk password")
        let part = "/dev/gpt/\(systemLabels.root)"
        s += [
            Step(.run(["geli", "init", "-b", "-g", "-B", "none", "-e", "AES-XTS", "-l", "256", "-s", "4096", "-J", "-",
                       part], input: pass), "encrypt the system partition"),
            Step(.run(["geli", "attach", "-j", "-", part], input: pass), "unlock the system partition"),
        ]
        s += zfsSystem(payload: payload, vdev: part + geliSuffix)
    }
    // The medium's repository only: nothing is fetched (backlog I8). The
    // static pkg, since base's pkg(7) would fetch pkg itself first.
    // The cache on the new system's disk: on the live medium `/var` is in memory, too small for a desktop's
    // packages, which `pkg` copies into its cache even from a `file://` repository.
    let cache = "\(t)/var/cache/pkg"
    s.append(Step(.run(["pkg-static", "-o", "PKG_CACHEDIR=\(cache)", "-r", t, "-R", payload.repositories, "install", "-y"]
                       + packages),
                  plan.desktop == .none ? "install the system's packages"
                      : "install the \(plan.desktop.rawValue) desktop"))
    if !firmware.isEmpty {
        s.append(Step(.run(["pkg-static", "-o", "PKG_CACHEDIR=\(cache)", "-r", t, "-R", payload.repositories, "install",
                            "-y"] + firmware),
                      "install the firmware for this computer's devices"))
    }
    s.append(Step(.run(["rm", "-rf", cache]), "remove the copies of the packages"))
    // With another root pkg only notes the packages' triggers (the databases of file types, icons, picture formats
    // and settings that GTK needs to start): they run inside the new system, with devices as bsdinstall gives it.
    s += [
        Step(.run(["mount", "-t", "devfs", "devfs", "\(t)/dev"]), "give the new system its devices"),
        // Where the programs they run find their libraries: otherwise written at boot, and without it each fails
        // and pkg says nothing.
        Step(.run(["chroot", t, "/usr/sbin/service", "ldconfig", "onestart"]), "list the new system's libraries"),
        Step(.run(["pkg-static", "-c", t, "triggers"]), "build the packages' databases"),
        Step(.run(["umount", "\(t)/dev"]), "take the devices away again"),
    ]
    let hash = Secret(plan.account.passwordHash + "\n")
    let a = plan.account
    s += [
        Step(.run(["pw", "-R", t, "useradd", "-n", a.login, "-c", a.fullName, "-m", "-G", "wheel,operator,video",
                   "-s", "/bin/sh", "-H", "0"], input: hash), "add the account \(a.login)"),
        // No root login, as Jaguar had none: the administrator becomes root
        // with doas and their own password (docs/system/installer.md §4.5).
        Step(.run(["pw", "-R", t, "usermod", "root", "-h", "-"]), "lock the root account"),
        Step(.write(path: "\(t)/usr/local/etc/doas.conf", contents: "permit :wheel\n"),
             "let administrators act as root with doas"),
    ]
    var rc = ["hostname=\(plan.hostname)", "keymap=\(plan.keymap)", "ifconfig_DEFAULT=DHCP", "dumpdev=AUTO"]
    if plan.layout.isZFS { rc.append("zfs_enable=YES") }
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
    ]
    // tzsetup(8)'s answer "no" to "Is this machine's CMOS clock set to UTC?": adjkerntz(8) then
    // keeps the kernel's offset from it.
    if plan.hardwareClock == .local {
        s.append(Step(.write(path: "\(t)/etc/wall_cmos_clock", contents: ""), "keep the hardware clock in local time"))
    }
    s += [
        // Encrypted swap is GELI with a one-time key, which swapon(8) attaches (`.eli`).
        Step(.append(path: "\(t)/etc/fstab",
                     contents: "/dev/gpt/\(systemLabels.swap)\(plan.layout == .encryptedZfs ? geliSuffix : "")"
                         + "\tnone\tswap\tsw\t0\t0\n"),
             "use the swap partition"),
    ]
    switch plan.layout {
    case .ufs: s.append(Step(.run(["umount", t]), "unmount the new system"))
    // Exported, so the installed system imports it as its own at boot.
    case .zfs: s.append(Step(.run(["zpool", "export", zfsPool]), "export the new system's pool"))
    case .encryptedZfs:
        s += [
            Step(.run(["zpool", "export", zfsPool]), "export the new system's pool"),
            Step(.run(["geli", "detach", "gpt/\(systemLabels.root)\(geliSuffix)"]), "lock the system partition"),
        ]
    }
    return s
}

/// `bsdinstall`'s "pedantically nuke any old labels": a new partition where a
/// pool's was would otherwise still show that pool to `zpool import` (its last
/// two labels lie at the partition's end, which nothing else writes). The
/// failure is ignored, since a partition with no labels fails, as `bsdinstall`
/// ignores it; and without ZFS on the medium `zpool` cannot run.
private func clearLabels(_ partitions: [String], payload: Payload) -> [Step] {
    guard payload.layouts.contains(where: \.isZFS) else { return [] }
    return partitions.map { p in
        Step(.run(["zpool", "labelclear", "-f", p]), "clear old ZFS labels from \(p)", failureIgnored: true)
    }
}

/// The suffix of a GELI provider's decrypted provider.
public let geliSuffix = ".eli"

/// The ZFS layout's pool, named as `bsdinstall` names it.
public let zfsPool = "zroot"
/// The memory disk unit and mount point the system image is read through for the ZFS layout.
public let systemImageUnit = "99"
public let systemImageMount = "/mnt/abyss-system"

/// The ZFS layout (docs/system/installer.md §4.4): `bsdinstall`'s pool and datasets on the
/// system partition, the system image's files copied in from a read-only memory
/// disk (the image is UFS, so it cannot be written as it is), and the pool told
/// to boot `ROOT/default` with the module loaded.
private func zfsSystem(payload: Payload, vdev: String) -> [Step] {
    let t = targetRoot, p = zfsPool
    func create(_ dataset: String, _ options: [String] = []) -> Step {
        Step(.run(["zfs", "create"] + options.flatMap { ["-o", $0] } + ["\(p)/\(dataset)"]), "create \(p)/\(dataset)")
    }
    let s = [
        Step(.run(["mkdir", "-p", t]), "make the mount point"),
        Step(.run(["zpool", "create", "-f", "-o", "altroot=\(t)", "-o", "cachefile=none", "-O", "compress=lz4",
                   "-O", "atime=off", "-m", "none", p, vdev]), "create the pool \(p)"),
        create("ROOT", ["mountpoint=none"]),
        create("ROOT/default", ["mountpoint=/"]),
        create("home", ["mountpoint=/home"]),
        create("tmp", ["mountpoint=/tmp", "exec=on", "setuid=off"]),
        create("usr", ["mountpoint=/usr", "canmount=off"]),
        create("usr/ports", ["setuid=off"]),
        create("usr/src"),
        create("var", ["mountpoint=/var", "canmount=off"]),
        create("var/audit", ["exec=off", "setuid=off"]),
        create("var/crash", ["exec=off", "setuid=off"]),
        create("var/log", ["exec=off", "setuid=off"]),
        create("var/mail", ["atime=on"]),
        create("var/tmp", ["setuid=off"]),
        Step(.run(["zpool", "set", "bootfs=\(p)/ROOT/default", p]), "boot \(p)/ROOT/default"),
        Step(.run(["mdconfig", "-a", "-t", "vnode", "-o", "readonly", "-f", payload.rootImage, "-u", systemImageUnit]),
             "open the system image"),
        Step(.run(["mkdir", "-p", systemImageMount]), "make the system image's mount point"),
        Step(.run(["mount", "-o", "ro", "/dev/md\(systemImageUnit)", systemImageMount]), "mount the system image"),
        // `home` and `tmp` are datasets already; the image's own entries for them would replace their mount points.
        Step(.run(["sh", "-c", "tar -C \(systemImageMount) --exclude ./home --exclude ./tmp -cf - . | tar -C \(t) -xpf -"]),
             "copy the system"),
        Step(.run(["umount", systemImageMount]), "unmount the system image"),
        Step(.run(["mdconfig", "-d", "-u", systemImageUnit]), "close the system image"),
        Step(.run(["chmod", "1777", "\(t)/tmp", "\(t)/var/tmp"]), "let everyone use the temporary directories"),
        // The image's table names a UFS root; the pool's datasets mount themselves.
        Step(.write(path: "\(t)/etc/fstab",
                    contents: "# Device\t\tMountpoint\tFStype\tOptions\tDump\tPass#\n"
                        + "/dev/gpt/\(systemLabels.esp)\t/boot/efi\tmsdosfs\trw,failok\t2\t2\n"),
             "write the file system table"),
        Step(.append(path: "\(t)/boot/loader.conf", contents: "zfs_load=\"YES\"\n"), "load ZFS at boot"),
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
            what = argv.map(quoted).joined(separator: " ") + (input.map { " < (\($0.name))" } ?? "")
        case .write(let path, let contents):
            what = "write \(quoted(path)): \(quoted(contents))"
        case .append(let path, let contents):
            what = "append \(quoted(path)): \(quoted(contents))"
        }
        return "\(i + 1). \(step.purpose)\n   \(what)" + (step.failureIgnored ? " (its failure is ignored)" : "")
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
