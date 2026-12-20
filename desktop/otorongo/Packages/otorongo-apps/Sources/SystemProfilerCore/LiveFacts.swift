// SPDX-License-Identifier: BSD-2-Clause
//
// System Profiler's facts from the running system: sysctl and the kernel
// environment through OtoPlatform, and two of the base system's programs,
// `devinfo` and `pciconf -lv`, which an ordinary user may run (`usbconfig`
// needs root: USB devices are in devinfo's tree, under their controller).

import Foundation
@_spi(Otorongo) import OtoPlatform

public struct LiveFacts: FactSource {
    public init() {}

    public func sysctlString(_ name: String) -> String? { Platform.sysctlString(name) }
    public func sysctlNumber(_ name: String) -> Int64? { Platform.sysctlNumber(name) }
    public func kernelEnvironment(_ name: String) -> String? { Platform.kernelEnvironment(name) }
    public func bootTime() -> Int64? { Platform.bootTime() }
    public func now() -> Int64 { Int64(Date().timeIntervalSince1970) }
    public func volumes() -> [VolumeFact] { Platform.volumes() }
    public func interfaceAddresses() -> [InterfaceAddressFact] { Platform.interfaceAddresses() }

    /// From /usr/sbin, where the base system keeps both; never from the search path.
    public func output(of argv: [String]) -> [UInt8]? {
        guard let name = argv.first, ["devinfo", "pciconf"].contains(name) else { return nil }
        let path = "/usr/sbin/\(name)"
        guard FileManager.default.isExecutableFile(atPath: path) else { return nil }
        let r = Spawn.run([path] + argv.dropFirst())
        return r.exitCode == 0 ? r.stdout : nil
    }
}
