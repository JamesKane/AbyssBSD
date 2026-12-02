// SPDX-License-Identifier: BSD-2-Clause
//
// Services declared in property lists (PHASE4 S4.4, SERVICES-IPC-BUNDLES §2),
// with `launchd.plist(5)`'s key names, as Apple's documentation gives them:
// `Label`, `ProgramArguments`, `MachServices`, `KeepAlive` and `Disabled`.
// One that isn't kept alive starts when its service is first looked up.
//
// What is read (**Proposed**): XML only; `ProgramArguments[0]` an absolute
// path; at most one name in `MachServices`, since a process is granted one;
// `KeepAlive` a Boolean, true meaning what it means for a component named to
// loginwindow: started with the session and restarted. Every other key is
// ignored. None of them can ask for the privileged connection.

import Foundation
@_spi(Otorongo) import OtoIPC

#if canImport(Glibc)
import Glibc
#endif

@_spi(Otorongo)
public struct LaunchAgent: Equatable, Sendable {
    public let label: String
    public let argv: [String]
    public let serviceName: String?
    public let keepAlive: Bool

    public init(label: String, argv: [String], serviceName: String?, keepAlive: Bool) {
        self.label = label; self.argv = argv; self.serviceName = serviceName; self.keepAlive = keepAlive
    }

    /// Where the system's are.
    public static let systemDirectory = "/usr/local/Otorongo/System/Library/LaunchAgents"
    /// The longest file read.
    static let maxBytes = 64 * 1024

    /// Why a file declares nothing.
    public struct Problem: Error, Equatable, CustomStringConvertible, Sendable {
        public let description: String
        init(_ description: String) { self.description = description }
    }

    /// The agent `data` declares, or nil when it says it is disabled.
    public static func parse(_ data: Data) throws(Problem) -> LaunchAgent? {
        guard data.count <= maxBytes else { throw Problem("too long") }
        // A binary list may name one object many times over (see AppKit's
        // `PropertyList`); an XML one starts with `<`.
        var text = data[...]
        if text.starts(with: [0xEF, 0xBB, 0xBF]) { text = text.dropFirst(3) }
        guard text.first(where: { $0 != 0x20 && $0 != 0x09 && $0 != 0x0A && $0 != 0x0D }) == 0x3C,
              let root = unsafe try? PropertyListSerialization.propertyList(from: data, options: [], format: nil)
                  as? [String: Any] else { throw Problem("not an XML property list of a dictionary") }
        if root["Disabled"] != nil {
            guard let disabled = root["Disabled"] as? Bool else { throw Problem("Disabled isn't a Boolean") }
            if disabled { return nil }
        }
        // The label names the component in the status and the journal.
        guard let label = root["Label"] as? String, Bootstrap.isValid(label) else { throw Problem("no usable Label") }
        guard let argv = root["ProgramArguments"] as? [String], argv.first?.utf8.first == 0x2F,
              !argv.contains(where: { $0.utf8.contains(0) }) else {
            throw Problem("ProgramArguments must start with an absolute path")
        }
        var keepAlive = false
        if let value = root["KeepAlive"] {
            guard let bool = value as? Bool else { throw Problem("only a Boolean KeepAlive is read") }
            keepAlive = bool
        }
        var serviceName: String?
        if let value = root["MachServices"] {
            guard let services = value as? [String: Any], services.count == 1, let name = services.keys.first else {
                throw Problem("MachServices must be a dictionary of one name")
            }
            guard Bootstrap.isValid(name), Bootstrap.owningPid(name) == nil else {
                throw Problem("MachServices names no system name")
            }
            serviceName = name
        }
        // Neither kept alive nor to be looked up: it would never start.
        guard keepAlive || serviceName != nil else { throw Problem("nothing would start it") }
        return LaunchAgent(label: label, argv: argv, serviceName: serviceName, keepAlive: keepAlive)
    }

    /// The `.plist` files in `directory`, in the order of their names' bytes,
    /// and what was wrong with those that declare nothing. A directory that
    /// isn't there declares nothing.
    public static func load(directory: String) -> (agents: [LaunchAgent], complaints: [String]) {
        var agents: [LaunchAgent] = [], complaints: [String] = []
        let names = (try? FileManager.default.contentsOfDirectory(atPath: directory)) ?? []
        for file in names.sorted(by: { $0.utf8.lexicographicallyPrecedes($1.utf8) })
        where Array(file.utf8).suffix(6) == Array(".plist".utf8) {
            let path = directory + "/" + file
            guard let data = contents(path) else {
                complaints.append("\(path): not a file that can be read")
                continue
            }
            do {
                if let agent = try parse(data) { agents.append(agent) }
            } catch {
                complaints.append("\(path): \(error)")
            }
        }
        return (agents, complaints)
    }

    /// A regular file's first bytes, one more than are allowed at most.
    /// Opened without blocking, so a FIFO left there holds nothing up.
    private static func contents(_ path: String) -> Data? {
        let fd = unsafe open(path, O_RDONLY | O_NONBLOCK | O_CLOEXEC)
        guard fd >= 0 else { return nil }
        defer { close(fd) }
        var st = stat()
        guard unsafe fstat(fd, &st) == 0, st.st_mode & S_IFMT == S_IFREG else { return nil }
        var bytes = [UInt8](repeating: 0, count: maxBytes + 1)
        var got = 0
        while got < bytes.count {
            let n = unsafe bytes.withUnsafeMutableBytes { unsafe read(fd, $0.baseAddress! + got, $0.count - got) }
            if n < 0 && errno == EINTR { continue }
            if n <= 0 { break }
            got += n
        }
        return Data(bytes.prefix(got))
    }

    /// What loginwindow supervises for `agents`, leaving out any whose label
    /// or service a component in `others`, or an earlier agent, already has.
    public static func components(for agents: [LaunchAgent], besides others: [ComponentSpec])
        -> (components: [ComponentSpec], complaints: [String]) {
        var labels = Set(others.map(\.name))
        var services = Set(others.compactMap(\.serviceName))
        var components: [ComponentSpec] = [], complaints: [String] = []
        for agent in agents {
            if labels.contains(agent.label) || agent.serviceName.map({ services.contains($0) }) == true {
                complaints.append("\(agent.label): its label or service is taken; ignored")
                continue
            }
            labels.insert(agent.label)
            if let s = agent.serviceName { services.insert(s) }
            components.append(ComponentSpec(name: agent.label, argv: agent.argv, serviceName: agent.serviceName,
                                            onDemand: !agent.keepAlive))
        }
        return (components, complaints)
    }
}
