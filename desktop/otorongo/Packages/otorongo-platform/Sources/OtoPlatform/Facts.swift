// SPDX-License-Identifier: BSD-2-Clause
//
// The machine's facts, for System Profiler (backlog D42): sysctl values, the
// kernel environment, the boot time, the volumes and the network interfaces.
// Each is nil or empty where the system doesn't say (Linux has no sysctl
// names or kernel environment), so callers leave the fact out.

internal import COtoPlatform

/// A mounted file system.
public struct VolumeFact: Equatable, Sendable {
    public var mountPoint: String, type: String, source: String
    public var totalBytes: UInt64, availableBytes: UInt64
    public init(mountPoint: String, type: String, source: String, totalBytes: UInt64, availableBytes: UInt64) {
        self.mountPoint = mountPoint; self.type = type; self.source = source
        self.totalBytes = totalBytes; self.availableBytes = availableBytes
    }
}

/// One address of a network interface.
public struct InterfaceAddressFact: Equatable, Sendable {
    public enum Kind: String, Sendable { case link, inet, inet6 }
    public var interface: String, isUp: Bool, kind: Kind, address: String
    public init(interface: String, isUp: Bool, kind: Kind, address: String) {
        self.interface = interface; self.isUp = isUp; self.kind = kind; self.address = address
    }
}

@_spi(Otorongo)
extension Platform {
    private static func text(_ buf: [CChar], _ n: Int32) -> String? {
        guard n > 0 else { return nil }
        return String(decoding: buf[0..<Int(n)].map { UInt8(bitPattern: $0) }, as: UTF8.self)
    }

    /// The string sysctl `name`; nil where there is none. A long one (GEOM's
    /// `kern.geom.conftxt`) is read whole, with room for it to grow a little meanwhile.
    public static func sysctlString(_ name: String) -> String? {
        let size = unsafe oto_sysctl_size(name)
        guard size > 0, size < 16 << 20 else { return nil }
        var buf = [CChar](repeating: 0, count: Int(size) + 4096)
        // The call first: an argument list is evaluated in order, and `buf` would be copied before it is filled.
        let n = unsafe oto_sysctl_string(name, &buf, buf.count)
        return text(buf, n)
    }

    /// The integer sysctl `name`; nil where there is none.
    public static func sysctlNumber(_ name: String) -> Int64? {
        var value: Int64 = 0
        return unsafe oto_sysctl_number(name, &value) == 0 ? value : nil
    }

    /// The kernel environment's `name`; nil when it is unset.
    public static func kernelEnvironment(_ name: String) -> String? {
        var buf = [CChar](repeating: 0, count: 256)
        let n = unsafe oto_kenv(name, &buf, buf.count)
        return text(buf, n)
    }

    /// When the system started, in seconds since 1970; nil where unknown.
    public static func bootTime() -> Int64? {
        let t = oto_boot_time()
        return t > 0 ? t : nil
    }

    /// The records `fill` writes: runs of `fields` NUL-terminated fields.
    private static func records(fields: Int, _ fill: (inout [CChar]) -> Int) -> [[String]] {
        var buf = [CChar](repeating: 0, count: 256 * 1024)
        let used = fill(&buf)
        guard used > 0 else { return [] }
        let parts = buf[0..<used].split(separator: 0, omittingEmptySubsequences: false)
            .map { String(decoding: $0.map { UInt8(bitPattern: $0) }, as: UTF8.self) }
        // The last NUL ends a field; split leaves an empty piece after it.
        let whole = parts.count - 1
        return stride(from: 0, to: whole - whole % fields, by: fields).map { Array(parts[$0..<$0 + fields]) }
    }

    /// Every mounted file system, with its size.
    public static func volumes() -> [VolumeFact] {
        records(fields: 5) { unsafe Int(oto_volumes(&$0, $0.count)) }.map {
            VolumeFact(mountPoint: $0[0], type: $0[1], source: $0[2], totalBytes: UInt64($0[3]) ?? 0,
                       availableBytes: UInt64($0[4]) ?? 0)
        }
    }

    /// Every address of every network interface, in the system's order.
    public static func interfaceAddresses() -> [InterfaceAddressFact] {
        records(fields: 4) { unsafe Int(oto_interfaces(&$0, $0.count)) }.compactMap {
            guard let kind = InterfaceAddressFact.Kind(rawValue: $0[2]) else { return nil }
            return InterfaceAddressFact(interface: $0[0], isUp: $0[1] == "1", kind: kind, address: $0[3])
        }
    }
}
