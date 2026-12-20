// SPDX-License-Identifier: BSD-2-Clause
//
// Facts given rather than asked for: the tests' and the scene's source.

@_spi(Otorongo) import OtoPlatform

@_spi(Otorongo)
public struct RecordedFacts: FactSource {
    public var strings: [String: String] = [:]
    public var numbers: [String: Int64] = [:]
    public var environment: [String: String] = [:]
    public var boot: Int64?
    public var clock: Int64 = 0
    public var mounted: [VolumeFact] = []
    public var addresses: [InterfaceAddressFact] = []
    /// Program outputs by their first word ("devinfo", "pciconf").
    public var outputs: [String: [UInt8]] = [:]

    public init() {}

    public func sysctlString(_ name: String) -> String? { strings[name] }
    public func sysctlNumber(_ name: String) -> Int64? { numbers[name] }
    public func kernelEnvironment(_ name: String) -> String? { environment[name] }
    public func bootTime() -> Int64? { boot }
    public func now() -> Int64 { clock }
    public func volumes() -> [VolumeFact] { mounted }
    public func interfaceAddresses() -> [InterfaceAddressFact] { addresses }
    public func output(of argv: [String]) -> [UInt8]? { argv.first.flatMap { outputs[$0] } }

    /// The Orange Pi 6 Plus under AbyssBSD (2026-12-20), with its captured
    /// devinfo, pciconf and GEOM outputs from `directory` (the tests' Fixtures).
    public static func orangePi(fixtures directory: String, read: (String) -> [UInt8]?) -> RecordedFacts {
        var f = RecordedFacts()
        f.environment = ["smbios.system.maker": "Cix Technology Group Co., Ltd.",
                         "smbios.system.product": "CIX Phecda Board", "smbios.bios.version": "1.3"]
        f.strings = ["hw.model": "ARM Cortex-A720 r0p1", "hw.machine_arch": "aarch64", "kern.ostype": "FreeBSD",
                     "kern.osrelease": "15.2-RELEASE", "kern.ident": "ABYSSBSD", "kern.hostname": "abyss"]
        f.numbers = ["hw.ncpu": 12, "hw.physmem": 33_824_735_232, "dev.cpu.0.freq": 1899]
        f.boot = 1_000_000
        f.clock = 1_000_000 + 2 * 86_400 + 3 * 3600 + 4 * 60
        f.mounted = [VolumeFact(mountPoint: "/", type: "ufs", source: "/dev/gpt/abyssroot", totalBytes: 103_000_000_000,
                                availableBytes: 61_000_000_000),
                     VolumeFact(mountPoint: "/dev", type: "devfs", source: "devfs", totalBytes: 1024, availableBytes: 0)]
        f.addresses = [InterfaceAddressFact(interface: "rge0", isUp: true, kind: .link, address: "c0:74:2b:f9:42:34"),
                       InterfaceAddressFact(interface: "rge0", isUp: true, kind: .inet, address: "192.168.0.20"),
                       InterfaceAddressFact(interface: "lo0", isUp: true, kind: .inet, address: "127.0.0.1"),
                       InterfaceAddressFact(interface: "lo0", isUp: true, kind: .inet6, address: "::1")]
        if let v = read("\(directory)/opi6p-version.txt") { f.strings["kern.version"] = String(decoding: v, as: UTF8.self) }
        if let c = read("\(directory)/opi6p-conftxt.txt") { f.strings["kern.geom.conftxt"] = String(decoding: c, as: UTF8.self) }
        f.outputs["devinfo"] = read("\(directory)/opi6p-devinfo.txt")
        f.outputs["pciconf"] = read("\(directory)/opi6p-pciconf.txt")
        return f
    }
}
