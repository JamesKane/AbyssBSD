// SPDX-License-Identifier: BSD-2-Clause
//
// What System Profiler shows (backlog D42), and the parsers that make it from
// the system's answers. Jaguar's Apple System Profiler is the model: an
// outline per tab, "System Profile" (the hardware, the software, the network)
// and "Devices and Volumes" (the device tree, PCI, disks, mounted volumes).
//
// No AppKit and no system access here: a `FactSource` gives the raw answers,
// so the tests give their own (fixtures captured on the Orange Pi 6 Plus and
// the build server). Every format is parsed as bytes. A fact the system
// doesn't give is left out, never shown blank or as zero.

@_spi(Otorongo) import OtoPlatform

/// One line of the outline: a title, a value, and what is under it.
public struct Fact: Equatable, Sendable {
    public var title: String
    public var value: String
    public var children: [Fact]
    public init(_ title: String, _ value: String = "", _ children: [Fact] = []) {
        self.title = title; self.value = value; self.children = children
    }
}

/// A tab and its outline.
public struct ProfileTab: Equatable, Sendable {
    public var title: String
    public var facts: [Fact]
    public init(_ title: String, _ facts: [Fact]) { self.title = title; self.facts = facts }
}

/// Where the facts come from: the system, or a test.
public protocol FactSource: Sendable {
    func sysctlString(_ name: String) -> String?
    func sysctlNumber(_ name: String) -> Int64?
    func kernelEnvironment(_ name: String) -> String?
    func bootTime() -> Int64?
    /// Seconds since 1970.
    func now() -> Int64
    func volumes() -> [VolumeFact]
    func interfaceAddresses() -> [InterfaceAddressFact]
    /// A program's output (`devinfo`, `pciconf -lv`); nil if it couldn't run or failed.
    func output(of argv: [String]) -> [UInt8]?
}

// MARK: - Bytes

private let newline = UInt8(ascii: "\n"), space = UInt8(ascii: " "), tab = UInt8(ascii: "\t")

private func lines(_ bytes: [UInt8]) -> [ArraySlice<UInt8>] {
    bytes.split(separator: newline, omittingEmptySubsequences: true)
}

private func text<C: Collection<UInt8>>(_ bytes: C) -> String { String(decoding: bytes, as: UTF8.self) }

private func trimmed(_ bytes: ArraySlice<UInt8>) -> ArraySlice<UInt8> {
    var s = bytes
    while let f = s.first, f == space || f == tab { s = s.dropFirst() }
    while let l = s.last, l == space || l == tab || l == UInt8(ascii: "\r") { s = s.dropLast() }
    return s
}

// MARK: - Sizes and times

/// A size as people read it: decimal units for disks ("1.0 TB"), as their makers count.
public func decimalSize(_ bytes: UInt64) -> String {
    unitSize(Double(bytes), base: 1000)
}

/// Memory, in binary units as the system counts it ("31.5 GB").
public func memorySize(_ bytes: UInt64) -> String {
    unitSize(Double(bytes), base: 1024)
}

private func unitSize(_ value: Double, base: Double) -> String {
    let units = ["bytes", "KB", "MB", "GB", "TB", "PB"]
    var v = value, i = 0
    while v >= base, i < units.count - 1 { v /= base; i += 1 }
    if i == 0 { return "\(Int(v)) bytes" }
    // One decimal below 100, none above: "31.5 GB", "240 GB".
    let tenths = Int((v * 10).rounded())
    return v >= 100 ? "\(Int(v.rounded())) \(units[i])" : "\(tenths / 10).\(tenths % 10) \(units[i])"
}

/// How long since boot: "3 days 4:05", "1 day 0:12", "0:07".
public func uptime(seconds: Int64) -> String {
    let s = max(0, seconds)
    let days = s / 86_400, hours = s % 86_400 / 3600, minutes = s % 3600 / 60
    let clock = "\(hours):\(minutes < 10 ? "0" : "")\(minutes)"
    return days == 0 ? clock : "\(days) day\(days == 1 ? "" : "s") \(clock)"
}

// MARK: - Parsers

/// `devinfo`'s tree: one device a line, two spaces deeper for each level.
public func parseDevinfo(_ bytes: [UInt8]) -> [Fact] {
    var stack: [(depth: Int, fact: Fact)] = []
    var roots: [Fact] = []
    func close(to depth: Int) {
        while let last = stack.last, last.depth >= depth {
            stack.removeLast()
            if let parent = stack.indices.last { stack[parent].fact.children.append(last.fact) } else { roots.append(last.fact) }
        }
    }
    for line in lines(bytes) {
        let depth = line.prefix { $0 == space }.count / 2
        let name = trimmed(line)
        guard !name.isEmpty else { continue }
        close(to: depth)
        stack.append((depth, Fact(text(name))))
    }
    close(to: 0)
    return roots
}

/// `pciconf -lv`: a device a header line (`nvme0@pci0:193:0:0:<tab>class=… vendor=0x1344 …`), then its
/// `key = 'value'` lines. Each device is titled by its driver's name (`nvme0`), with what it is beside it and
/// its maker, class, IDs and address under it.
public func parsePciconf(_ bytes: [UInt8]) -> [Fact] {
    var devices: [Fact] = []
    var current: (driver: String, address: String, ids: [String: String], words: [String: String])?
    func finish() {
        guard let c = current else { return }
        let vendor = c.words["vendor"], device = c.words["device"]
        let title = [vendor, device].compactMap { $0 }.joined(separator: " ")
        var children: [Fact] = []
        if let vendor { children.append(Fact("Vendor", vendor)) }
        if let device { children.append(Fact("Device", device)) }
        let kind = [c.words["class"], c.words["subclass"]].compactMap { $0 }.joined(separator: ", ")
        if !kind.isEmpty { children.append(Fact("Class", kind)) }
        if let v = c.ids["vendor"], let d = c.ids["device"] { children.append(Fact("Vendor and Device ID", "\(v) \(d)")) }
        children.append(Fact("Address", c.address))
        // pciconf names a device no driver took "noneN".
        if c.driver.hasPrefix("none") { children.append(Fact("Driver", "None")) }
        devices.append(Fact(c.driver, title, children))
        current = nil
    }
    for line in lines(bytes) {
        if line.first != space && line.first != tab {
            finish()
            // name@pci0:b:d:f:<tab>key=value …
            guard let at = line.firstIndex(of: UInt8(ascii: "@")) else { continue }
            let rest = line[line.index(after: at)...]
            let address = rest.prefix { $0 != tab && $0 != space }
            var ids: [String: String] = [:]
            for word in rest.dropFirst(address.count).split(whereSeparator: { $0 == space || $0 == tab }) {
                guard let eq = word.firstIndex(of: UInt8(ascii: "=")) else { continue }
                ids[text(word[..<eq])] = text(word[word.index(after: eq)...])
            }
            var a = address
            if a.last == UInt8(ascii: ":") { a = a.dropLast() }
            current = (text(line[..<at]), text(a), ids, [:])
        } else if current != nil {
            let body = trimmed(line)
            guard let eq = body.firstIndex(of: UInt8(ascii: "=")) else { continue }
            let key = text(trimmed(body[..<eq]))
            var value = trimmed(body[body.index(after: eq)...])
            if value.first == UInt8(ascii: "'"), value.last == UInt8(ascii: "'"), value.count >= 2 {
                value = value.dropFirst().dropLast()
            }
            if !value.isEmpty { current?.words[key] = text(value) }
        }
    }
    finish()
    return devices
}

/// GEOM's `kern.geom.conftxt`: `depth CLASS name mediasize sectorsize …`, with `ty TYPE` on a partition.
/// Each disk with its size, its partitions under it, and their labels (the made-up `gptid/`, `ufsid/` and
/// `diskid/` names left out). An empty drive (size 0) is left out.
public func parseConftxt(_ bytes: [UInt8]) -> [Fact] {
    var disks: [Fact] = []
    for line in lines(bytes) {
        let words = line.split(separator: space).map { text($0) }
        guard words.count >= 4, let size = UInt64(words[3]) else { continue }
        switch (words[0], words[1]) {
        case ("0", "DISK"):
            guard size > 0 else { continue }
            disks.append(Fact(words[2], decimalSize(size)))
        case ("1", "PART"):
            guard !disks.isEmpty else { continue }
            var children: [Fact] = []
            if let ty = words.firstIndex(of: "ty"), ty + 1 < words.count { children.append(Fact("Type", words[ty + 1])) }
            disks[disks.count - 1].children.append(Fact(words[2], decimalSize(size), children))
        case ("2", "LABEL"):
            let name = words[2]
            guard !["gptid/", "ufsid/", "diskid/"].contains(where: { name.hasPrefix($0) }),
                  let d = disks.indices.last, let p = disks[d].children.indices.last else { continue }
            disks[d].children[p].children.append(Fact("Label", name))
        default:
            continue
        }
    }
    // conftxt lists the partitions last first.
    for d in disks.indices { disks[d].children.reverse() }
    return disks
}

/// `kern.version`'s first line, which names the kernel.
public func kernelName(_ version: String) -> String {
    text(trimmed(ArraySlice(lines(Array(version.utf8)).first ?? [])))
}

// MARK: - The report

/// File systems that hold nothing a person keeps, left out of Volumes.
private let pseudoFileSystems: Set<String> = [
    "devfs", "fdescfs", "procfs", "linprocfs", "linsysfs", "proc", "sysfs", "devtmpfs", "devpts", "cgroup",
    "cgroup2", "securityfs", "debugfs", "tracefs", "pstore", "bpf", "configfs", "fusectl", "mqueue", "hugetlbfs",
    "autofs", "binfmt_misc", "selinuxfs", "efivarfs", "nsfs", "ramfs", "overlay", "squashfs",
]

public enum SystemReport {
    public static let profileTitle = "System Profile", devicesTitle = "Devices and Volumes"

    public static func make(from s: any FactSource) -> [ProfileTab] {
        [ProfileTab(profileTitle, [hardware(s), software(s), network(s)].compactMap { $0 }),
         ProfileTab(devicesTitle, [deviceTree(s), pci(s), disks(s), volumes(s)].compactMap { $0 })]
    }

    /// A row for each value given, none for a nil one.
    private static func rows(_ pairs: [(String, String?)]) -> [Fact] {
        pairs.compactMap { title, value in value.flatMap { $0.isEmpty ? nil : Fact(title, $0) } }
    }

    static func hardware(_ s: any FactSource) -> Fact? {
        let cpus = s.sysctlNumber("hw.ncpu").flatMap { $0 > 0 ? String($0) : nil }
        let speed = s.sysctlNumber("dev.cpu.0.freq").flatMap { $0 > 0 ? "\($0) MHz" : nil }
        let memory = s.sysctlNumber("hw.physmem").flatMap { $0 > 0 ? memorySize(UInt64($0)) : nil }
        let facts = rows([
            ("Machine Maker", s.kernelEnvironment("smbios.system.maker")),
            ("Machine Model", s.kernelEnvironment("smbios.system.product")),
            ("Firmware Version", s.kernelEnvironment("smbios.bios.version")),
            ("Processor", s.sysctlString("hw.model")),
            ("Number Of Processors", cpus),
            ("Processor Speed", speed),
            ("Memory", memory),
            ("Architecture", s.sysctlString("hw.machine_arch")),
        ])
        return facts.isEmpty ? nil : Fact("Hardware Overview", "", facts)
    }

    static func software(_ s: any FactSource) -> Fact? {
        let system = s.sysctlString("kern.ostype").map { os in s.sysctlString("kern.osrelease").map { "\(os) \($0)" } ?? os }
        let since = s.bootTime().map { uptime(seconds: s.now() - $0) }
        let facts = rows([
            ("System Version", system),
            ("Kernel", s.sysctlString("kern.version").map(kernelName)),
            ("Kernel Configuration", s.sysctlString("kern.ident")),
            ("Computer Name", s.sysctlString("kern.hostname")),
            ("Time Since Boot", since),
        ])
        return facts.isEmpty ? nil : Fact("Software Overview", "", facts)
    }

    static func network(_ s: any FactSource) -> Fact? {
        var order: [String] = [], byName: [String: [InterfaceAddressFact]] = [:]
        for a in s.interfaceAddresses() {
            if byName[a.interface] == nil { order.append(a.interface) }
            byName[a.interface, default: []].append(a)
        }
        let interfaces = order.map { name -> Fact in
            let addresses = byName[name] ?? []
            let children = addresses.map { a -> Fact in
                switch a.kind {
                case .link: Fact("Hardware Address", a.address)
                case .inet: Fact("IPv4 Address", a.address)
                case .inet6: Fact("IPv6 Address", a.address)
                }
            }
            return Fact(name, addresses.contains { $0.isUp } ? "Up" : "Down", children)
        }
        return interfaces.isEmpty ? nil : Fact("Network Overview", "", interfaces)
    }

    static func deviceTree(_ s: any FactSource) -> Fact? {
        guard let out = s.output(of: ["devinfo"]) else { return nil }
        let tree = parseDevinfo(out)
        return tree.isEmpty ? nil : Fact("Device Tree", "", tree)
    }

    static func pci(_ s: any FactSource) -> Fact? {
        guard let out = s.output(of: ["pciconf", "-lv"]) else { return nil }
        let devices = parsePciconf(out)
        return devices.isEmpty ? nil : Fact("PCI", "\(devices.count) devices", devices)
    }

    static func disks(_ s: any FactSource) -> Fact? {
        guard let conf = s.sysctlString("kern.geom.conftxt") else { return nil }
        let disks = parseConftxt(Array(conf.utf8))
        return disks.isEmpty ? nil : Fact("Disks", "", disks)
    }

    static func volumes(_ s: any FactSource) -> Fact? {
        let volumes = s.volumes().filter { !pseudoFileSystems.contains($0.type) && $0.totalBytes > 0 }
        let facts = volumes.map { v in
            Fact(v.mountPoint, decimalSize(v.totalBytes), [
                Fact("Type", v.type), Fact("Mounted From", v.source),
                Fact("Capacity", decimalSize(v.totalBytes)), Fact("Available", decimalSize(v.availableBytes)),
            ])
        }
        return facts.isEmpty ? nil : Fact("Volumes", "", facts)
    }

    /// Facts as text, for Copy: "Title: Value", indented a tab for each level.
    public static func text(of facts: [Fact], depth: Int = 0) -> String {
        facts.map { f in
            let indent = String(repeating: "\t", count: depth)
            let line = f.value.isEmpty ? "\(indent)\(f.title)" : "\(indent)\(f.title): \(f.value)"
            return ([line] + (f.children.isEmpty ? [] : [text(of: f.children, depth: depth + 1)])).joined(separator: "\n")
        }.joined(separator: "\n")
    }
}
