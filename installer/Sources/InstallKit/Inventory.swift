// SPDX-License-Identifier: BSD-2-Clause
//
// The machine's disks as GEOM describes them (`kern.geom.confxml`): what
// `geom disk list` and `gpart show -l` print, from one document read at one
// moment, as bsdinstall's partition editor reads it through libgeom.

/// A partition of a disk's table.
public struct Partition: Sendable, Equatable, Codable {
    public var name: String
    /// gpart's index: `ada0p3` is 3.
    public var index: Int
    /// gpart's name of its type (`freebsd-ufs`, `efi`, `ms-basic-data`, ...),
    /// or `!<uuid>` for one gpart has no name for.
    public var type: String
    /// The GPT label, if it has one.
    public var label: String?
    public var bytes: UInt64
    /// Something holds it open: a mount, swap, a pool.
    public var busy: Bool
    /// Its first and last sectors on the disk, as `gpart show` prints them.
    public var start: UInt64
    public var end: UInt64
    /// The exported ZFS pool its labels name, as `zpool import` lists it; nil for none
    /// (or for pools not read: `Inventory.exportedPoolsRead`).
    public var pool: String?

    public init(name: String, index: Int, type: String, label: String?, bytes: UInt64, busy: Bool,
                start: UInt64 = 0, end: UInt64 = 0, pool: String? = nil) {
        self.name = name; self.index = index; self.type = type; self.label = label; self.bytes = bytes
        self.busy = busy; self.start = start; self.end = end; self.pool = pool
    }
}

/// A partition table.
public struct PartitionTable: Sendable, Equatable {
    /// `GPT`, `MBR`, `BSD`.
    public var scheme: String
    public var partitions: [Partition]
}

/// A disk: a provider of GEOM's DISK class (or MD's, a memory disk).
public struct Disk: Sendable, Equatable {
    public enum Kind: Sendable, Equatable { case disk, memory }
    public var name: String
    public var kind: Kind
    /// The serial number (`ident`); empty where the device gives none.
    public var serial: String
    /// The model (`descr`).
    public var model: String
    public var bytes: UInt64
    public var sectorBytes: UInt64
    /// Something holds the disk or one of its partitions open.
    public var busy: Bool
    public var table: PartitionTable?
    /// Partitions of a table inside one of this disk's partitions (an MBR
    /// slice's BSD label): what an erase would also lose.
    public var nested: [Partition]

    /// Every partition on the disk, nested ones included.
    public var allPartitions: [Partition] { (table?.partitions ?? []) + nested }
}

/// What GEOM knows of the machine's disks.
public struct Inventory: Sendable, Equatable {
    public var disks: [Disk]
    /// Disks that are part of a ZFS pool now (an imported pool's vdevs).
    public var poolDisks: Set<String>
    /// The partitions under an imported pool's vdevs, directly or through a label or GELI.
    public var poolPartitions: Set<String>
    /// Whether the exported pools were read (`noteExportedPools`), so each partition's `pool` says
    /// which one its labels name. Until then a `freebsd-zfs` partition may hold any pool.
    public var exportedPoolsRead: Bool

    public init(disks: [Disk], poolDisks: Set<String> = [], poolPartitions: Set<String> = [],
                exportedPoolsRead: Bool = false) {
        self.disks = disks; self.poolDisks = poolDisks; self.poolPartitions = poolPartitions
        self.exportedPoolsRead = exportedPoolsRead
    }

    public func disk(_ name: String) -> Disk? { disks.first { $0.name == name } }

    /// The partition a device path or provider name is: `/dev/ada0p3`, `ada0p3`,
    /// `gpt/abyssroot`. Nil for a whole disk or a name it cannot place.
    public func partition(named device: String) -> Partition? {
        var name = device
        if name.hasPrefix("/dev/") { name = String(name.dropFirst(5)) }
        for d in disks {
            if name.hasPrefix("gpt/"), let p = d.allPartitions.first(where: { $0.label == String(name.dropFirst(4)) }) {
                return p
            }
            if let p = d.allPartitions.first(where: { $0.name == name }) { return p }
        }
        return nil
    }

    /// Notes the exported pools `zpool import` lists (its output, as bytes): each partition a pool's
    /// configuration names gets that pool's name. Pools are read only when every device of every pool
    /// listed is placed on a partition here; one it cannot place (a whole disk, a `diskid/` name)
    /// leaves them unread, so a `freebsd-zfs` partition is still taken to hold an unknown pool.
    public mutating func noteExportedPools(zpoolImport output: [UInt8]) {
        var found: [String: String] = [:]   // partition → pool
        var pool: String?
        var inConfig = false
        for raw in output.split(separator: UInt8(ascii: "\n"), omittingEmptySubsequences: false) {
            let line = String(decoding: raw, as: UTF8.self)
            let words = line.split(whereSeparator: { $0 == " " || $0 == "\t" }).map(String.init)
            guard let first = words.first else { continue }
            if first == "pool:" {
                pool = words.count > 1 ? words[1] : nil
                inConfig = false
                continue
            }
            if first == "config:" { inConfig = true; continue }
            guard inConfig, let pool, line.hasPrefix("\t") else {
                if !line.hasPrefix("\t") && first.hasSuffix(":") { inConfig = false }
                continue
            }
            // The pool's own line, and the groupings (`mirror-0`, `raidz1-0`, `logs`, ...), are not devices.
            if first == pool || first.contains("-") && !first.contains("/") && words.count > 1
                || ["logs", "cache", "spares", "special", "dedup"].contains(first) {
                continue
            }
            var device = first
            if device.hasSuffix(".eli") { device = String(device.dropLast(4)) }
            guard let p = partition(named: device) else { return }
            found[p.name] = pool
        }
        func named(_ ps: [Partition]) -> [Partition] {
            ps.map { p in
                var p = p
                p.pool = found[p.name]
                return p
            }
        }
        disks = disks.map { d in
            var d = d
            if let t = d.table { d.table = PartitionTable(scheme: t.scheme, partitions: named(t.partitions)) }
            d.nested = named(d.nested)
            return d
        }
        exportedPoolsRead = true
    }

    /// The disk a device path or provider name lies on: `/dev/ada0p3`,
    /// `ada0p3`, `gpt/abyssroot`, `/dev/gpt/abyssroot`.
    public func disk(holding device: String) -> Disk? {
        var name = device
        if name.hasPrefix("/dev/") { name = String(name.dropFirst(5)) }
        if name.hasPrefix("gpt/") {
            let label = String(name.dropFirst(4))
            return disks.first { $0.allPartitions.contains { $0.label == label } }
        }
        return disks.first { d in d.name == name || d.allPartitions.contains { $0.name == name } }
    }
}

extension Inventory {
    /// Reads `kern.geom.confxml`, as `sysctl -b` gives it (with the
    /// string's NUL at the end) or without.
    public init(confxml: [UInt8]) throws(XMLError) {
        let mesh = try parseXML(Array(confxml.prefix { $0 != 0 }))
        guard mesh.name == "mesh" else { throw XMLError(offset: 0, reason: "the root is <\(mesh.name)>, not <mesh>") }

        struct Provider { var name: String, geom: String, busy: Bool, config: XMLElement?, mediaSize: UInt64,
                          sectorSize: UInt64 }
        var providers: [String: Provider] = [:]       // by id
        var geomClass: [String: String] = [:]         // geom id → class name
        var consumed: [String: [String]] = [:]        // geom id → provider ids its consumers open
        var geoms: [(cls: String, geom: XMLElement)] = []
        for cls in mesh.children("class") {
            let clsName = cls.value("name") ?? ""
            for g in cls.children("geom") {
                let id = g.attributes["id"] ?? ""
                geomClass[id] = clsName
                geoms.append((clsName, g))
                consumed[id] = g.children("consumer").compactMap { $0.child("provider")?.attributes["ref"] }
                for p in g.children("provider") {
                    providers[p.attributes["id"] ?? ""] = Provider(
                        name: p.value("name") ?? "", geom: id, busy: Self.busy(p.value("mode")), config: p.child("config"),
                        mediaSize: UInt64(p.value("mediasize") ?? "") ?? 0,
                        sectorSize: UInt64(p.value("sectorsize") ?? "") ?? 0)
                }
            }
        }
        // A PART geom's table, and the disk-level provider it sits on.
        func table(of g: XMLElement) -> PartitionTable {
            let config = g.child("config")
            var parts: [Partition] = g.children("provider").map { p in
                let c = p.child("config")
                return Partition(name: p.value("name") ?? "", index: Int(c?.value("index") ?? "") ?? 0,
                                 type: c?.value("type") ?? "", label: c?.value("label").flatMap { $0.isEmpty ? nil : $0 },
                                 bytes: UInt64(p.value("mediasize") ?? "") ?? 0, busy: Self.busy(p.value("mode")),
                                 start: UInt64(c?.value("start") ?? "") ?? 0, end: UInt64(c?.value("end") ?? "") ?? 0)
            }
            parts.sort { $0.index < $1.index }
            return PartitionTable(scheme: config?.value("scheme") ?? "", partitions: parts)
        }
        // The DISK or MD provider underneath `providerID`, through PART, LABEL (`gpt/...`) and
        // ELI (`.eli`) geoms, and the partition it passes through on its way there.
        func base(of providerID: String) -> (disk: String, partition: String?)? {
            var id = providerID
            var partition: String?
            for _ in 0..<8 {
                guard let p = providers[id] else { return nil }
                let cls = geomClass[p.geom] ?? ""
                if cls == "DISK" || cls == "MD" { return (id, partition) }
                guard ["PART", "LABEL", "ELI"].contains(cls), let below = consumed[p.geom]?.first else { return nil }
                if cls == "PART" { partition = p.name }
                id = below
            }
            return nil
        }

        var disks: [String: Disk] = [:]                // by provider id
        for (id, p) in providers {
            let cls = geomClass[p.geom] ?? ""
            guard cls == "DISK" || cls == "MD" else { continue }
            // A drive with no medium (an empty CD drive) is no disk to install on.
            guard p.mediaSize > 0 else { continue }
            disks[id] = Disk(name: p.name, kind: cls == "MD" ? .memory : .disk,
                             serial: p.config?.value("ident") ?? "", model: p.config?.value("descr") ?? "",
                             bytes: p.mediaSize, sectorBytes: p.sectorSize, busy: p.busy, table: nil, nested: [])
        }
        var pools: Set<String> = [], poolParts: Set<String> = []
        for (cls, g) in geoms {
            let id = g.attributes["id"] ?? ""
            switch cls {
            case "PART":
                // A table on a disk, or on another table's partition (an MBR slice's BSD label); not
                // one on a label or GELI provider, which is no partition of the disk's own.
                guard let below = consumed[id]?.first, let (diskID, _) = base(of: below), disks[diskID] != nil,
                      providers[below].map({ ["DISK", "MD", "PART"].contains(geomClass[$0.geom] ?? "") }) == true
                else { continue }
                let t = table(of: g)
                if below == diskID { disks[diskID]?.table = t } else { disks[diskID]?.nested += t.partitions }
            case "ZFS::VDEV":
                // A vdev geom may consume several providers (one per vdev of the pool).
                for below in consumed[id] ?? [] {
                    guard let (diskID, partition) = base(of: below), let name = disks[diskID]?.name else { continue }
                    pools.insert(name)
                    if let partition { poolParts.insert(partition) }
                }
            default:
                break
            }
        }
        self.init(disks: disks.values.sorted { $0.name < $1.name }, poolDisks: pools, poolPartitions: poolParts)
    }

    /// `r0w0e0` is free; any count is someone holding it.
    static func busy(_ mode: String?) -> Bool {
        guard let mode else { return false }
        return mode.utf8.contains { $0 >= UInt8(ascii: "1") && $0 <= UInt8(ascii: "9") }
    }
}
