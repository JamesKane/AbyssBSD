// SPDX-License-Identifier: BSD-2-Clause
//
// What About This Computer says about the machine (PHASE4 S2.5).

import Foundation
@_spi(Otorongo) import OtoPlatform
#if canImport(Glibc)
import Glibc
#endif

package struct ComputerInfo: Equatable, Sendable {
    /// The system and its release: "FreeBSD 15.1".
    package var system: String
    package var memoryMB: Int
    package var processor: String

    package init(system: String, memoryMB: Int, processor: String) {
        self.system = system; self.memoryMB = memoryMB; self.processor = processor
    }

    package static func current() -> ComputerInfo {
        var name = utsname()
        _ = unsafe uname(&name)
        func text<T>(_ field: T) -> String {
            unsafe withUnsafeBytes(of: field) { unsafe String(decoding: $0.prefix { $0 != 0 }, as: UTF8.self) }
        }
        let pages = sysconf(Int32(_SC_PHYS_PAGES)), size = sysconf(Int32(_SC_PAGESIZE))
        return ComputerInfo(system: system(name: text(name.sysname), release: text(name.release)),
                            memoryMB: pages > 0 && size > 0 ? Int(Int64(pages) * Int64(size) / 1_048_576) : 0,
                            processor: processorName() ?? text(name.machine))
    }

    /// The release up to its first "-": the rest names the build.
    static func system(name: String, release: String) -> String {
        let short = Array(release.utf8).prefix { $0 != UInt8(ascii: "-") }
        return "\(name) \(String(decoding: short, as: UTF8.self))"
    }

    private static func processorName() -> String? {
        Platform.hardwareModel()
            ?? FileManager.default.contents(atPath: "/proc/cpuinfo").flatMap { processorName(cpuinfo: [UInt8]($0)) }
    }

    /// The first "model name" line of Linux's /proc/cpuinfo.
    static func processorName(cpuinfo: [UInt8]) -> String? {
        let wanted = Array("model name".utf8)
        for line in cpuinfo.split(separator: UInt8(ascii: "\n")) where line.starts(with: wanted) {
            guard let colon = line.firstIndex(of: UInt8(ascii: ":")) else { continue }
            let value = line[line.index(after: colon)...].drop { $0 == UInt8(ascii: " ") }
            if !value.isEmpty { return String(decoding: value, as: UTF8.self) }
        }
        return nil
    }
}
