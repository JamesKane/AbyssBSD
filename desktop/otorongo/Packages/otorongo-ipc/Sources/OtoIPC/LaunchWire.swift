// SPDX-License-Identifier: BSD-2-Clause
//
// Talking to `lsd`, the session's one launcher (PHASE4 S3.3, D7). A client
// is anything that opens an application: `open`, the Dock, the Finder,
// `NSWorkspace`.
//
// One request on each connection. "launch" names an application by its
// identifier, its name or its bundle's path, with files (absolute paths or
// URLs) for it; "find" only says which application that is. A reply is
// {ok: true, …} or {ok: false, error}.

@_spi(Otorongo) import OtoPlatform

#if canImport(Glibc)
import Glibc
#endif

@_spi(Otorongo)
public enum LaunchWire {
    public static let serviceName = "com.otorongo.lsd"
    /// How many files one request names, and how long each may be.
    public static let maxFiles = 256
    public static let maxTextBytes = 4096

    /// Which application a request is about.
    public enum Target: Equatable, Sendable {
        case identifier(String)
        case name(String)
        case path(String)

        var field: (String, String) {
            switch self {
            case .identifier(let s): ("identifier", s)
            case .name(let s): ("name", s)
            case .path(let s): ("path", s)
            }
        }
    }

    public enum Request: Equatable, Sendable {
        case launch(Target, files: [String])
        case find(Target)
        /// Which application a running process is.
        case identify(pid: Int32)
    }

    /// What `lsd` knows of an application.
    public struct Application: Equatable, Sendable {
        public var identifier: String
        public var name: String
        public var path: String
        public var icon: String
        public var isAccessory: Bool

        public init(identifier: String, name: String, path: String, icon: String = "", isAccessory: Bool = false) {
            self.identifier = identifier; self.name = name; self.path = path
            self.icon = icon; self.isAccessory = isAccessory
        }
    }

    // MARK: - Requests

    public static func encode(_ request: Request) throws(IPCError) -> Msg {
        var m = Msg()
        switch request {
        case .identify(let pid):
            m.set("method", "identify")
            m.set("pid", UInt64(max(pid, 0)))
        case .find(let target):
            m.set("method", "find")
            try set(target, in: &m)
        case .launch(let target, let files):
            m.set("method", "launch")
            try set(target, in: &m)
            guard files.count <= maxFiles else { throw .tooLarge(files.count) }
            var list = Msg()
            for (n, file) in files.enumerated() { list.set(String(n), try checked(file)) }
            m.set("files", bytes: try list.pack())
        }
        return m
    }

    public static func decodeRequest(_ m: Msg) throws(IPCError) -> Request {
        if m.string("method") == "identify" {
            guard let pid = m.uint64("pid"), pid > 0, pid <= Int32.max else { throw .malformed("not a process") }
            return .identify(pid: Int32(pid))
        }
        let targets: [Target] = [m.string("identifier").map(Target.identifier), m.string("name").map(Target.name),
                                 m.string("path").map(Target.path)].compactMap { $0 }
        guard targets.count == 1 else { throw .malformed("a request names one application") }
        _ = try checked(targets[0].field.1)
        switch m.string("method") {
        case "find": return .find(targets[0])
        case "launch":
            guard let bytes = m.bytes("files") else { throw .malformed("a launch without its files") }
            let list = try Msg.unpack(bytes)
            var files: [String] = []
            while let file = list.string(String(files.count)) {
                guard files.count < maxFiles else { throw .tooLarge(files.count) }
                files.append(try checked(file))
            }
            return .launch(targets[0], files: files)
        default: throw .malformed("an unknown request")
        }
    }

    private static func set(_ target: Target, in m: inout Msg) throws(IPCError) {
        let (name, value) = target.field
        m.set(name, try checked(value))
    }

    private static func checked(_ s: String) throws(IPCError) -> String {
        guard !s.isEmpty, s.utf8.count <= maxTextBytes, !s.utf8.contains(0) else {
            throw .malformed("an empty or oversized name")
        }
        return s
    }

    // MARK: - Replies

    public static func refusal(_ why: String) -> Msg {
        var m = Msg()
        m.set("ok", false)
        m.set("error", why)
        return m
    }

    public static func launched(_ pids: [Int32]) -> Msg {
        var m = Msg()
        m.set("ok", true)
        for (n, pid) in pids.enumerated() { m.set("pid\(n)", UInt64(max(pid, 0))) }
        return m
    }

    public static func found(_ application: Application) -> Msg {
        var m = Msg()
        m.set("ok", true)
        m.set("identifier", application.identifier)
        m.set("name", application.name)
        m.set("path", application.path)
        m.set("icon", application.icon)
        m.set("accessory", application.isAccessory)
        return m
    }

    // MARK: - Calling

    public enum Failure: Error, Equatable, Sendable, CustomStringConvertible {
        /// `lsd` said no, in its words.
        case refused(String)
        /// It couldn't be asked, or its answer wasn't one.
        case unreachable(IPCError)

        public var description: String {
            switch self {
            case .refused(let why): why
            case .unreachable(let error): "lsd can't be reached: \(error)"
            }
        }
    }

    /// How long a call waits for `lsd`.
    public static let timeout = 5.0

    /// Start an application: the pids of what was started.
    public static func launch(_ target: Target, files: [String] = []) throws(Failure) -> [Int32] {
        let reply = try call(.launch(target, files: files))
        var pids: [Int32] = []
        while pids.count <= maxFiles, let pid = reply.uint64("pid\(pids.count)") {
            pids.append(Int32(truncatingIfNeeded: pid))
        }
        return pids
    }

    public static func find(_ target: Target) throws(Failure) -> Application {
        try application(try call(.find(target)))
    }

    /// The application process `pid` is.
    public static func identify(pid: Int32) throws(Failure) -> Application {
        try application(try call(.identify(pid: pid)))
    }

    private static func application(_ reply: Msg) throws(Failure) -> Application {
        guard let identifier = reply.string("identifier"), let name = reply.string("name"),
              let path = reply.string("path") else {
            throw .unreachable(.malformed("lsd's reply names no application"))
        }
        return Application(identifier: identifier, name: name, path: path, icon: reply.string("icon") ?? "",
                           isAccessory: reply.bool("accessory") ?? false)
    }

    private static func call(_ request: Request) throws(Failure) -> Msg {
        var reply: Msg
        do throws(IPCError) {
            let message = try encode(request)
            let connection = try Bootstrap.lookUp(serviceName)
            Bootstrap.applyTimeouts(connection.raw, seconds: timeout)
            try IPC.send(message, on: connection.raw)
            reply = try IPC.receive(on: connection.raw)
        } catch {
            throw .unreachable(error)
        }
        reply.closeFDs()
        guard reply.bool("ok") == true else { throw .refused(reply.string("error") ?? "refused") }
        return reply
    }
}
