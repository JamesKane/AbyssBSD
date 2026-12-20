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
//
// "identify" says which application a running process is, and
// "identify-all" which each of several are (`NSWorkspace`'s list): one
// request, since `lsd` answers one client at a time. Its reply holds
// "app<n>", a packed "found" reply, for each process n it knows, up to
// "answered": it stops early rather than outgrow a record, and is asked for
// the rest.
//
// "handler" says which application opens a file, by its name's extension.
// "scheme" says which application opens URLs of a scheme (`http`, `mailto`),
// by the `x-scheme-handler/<scheme>` type it says it handles; the dbus-bridge's
// portals ask it.
// "list" gives every application there is, from one "offset" on, in the same
// form as "identify-all", with "more" true while there are others after.

@_spi(Otorongo) import OtoPlatform

#if canImport(Glibc)
import Glibc
#endif

@_spi(Otorongo)
public enum LaunchWire {
    public static let serviceName = "com.otorongo.lsd"
    /// What tells a program in a bundle which of its trailing arguments are
    /// the files an open request handed it: this many, counted from the end.
    /// `lsd` sets it for exactly that, and takes it out of the environment of
    /// everything else it starts; the program takes it out of its own once
    /// read, so that nothing it starts reads it again. A bundle started any
    /// other way (a shell, say) has files by none of its arguments.
    public static let openFilesVariable = "OTO_OPEN_FILES"
    /// How many files one request names, and how long each may be.
    public static let maxFiles = 256
    public static let maxTextBytes = 4096
    /// How many processes one "identify-all" asks about.
    public static let maxProcesses = 32
    /// More applications than a "list" ever goes through.
    public static let maxApplications = 8192
    /// A reply's applications may take this much, leaving room in a record.
    static let maxIdentifiedBytes = 48 * 1024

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
        case identifyAll([Int32])
        /// Which application opens the file at this path.
        case handler(String)
        case list(offset: Int)
        /// Every service an application declares (`NSServices`), from one "offset" on.
        case services(offset: Int)
        /// Which application opens URLs of this scheme (lower case).
        case scheme(String)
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

    /// One service an application provides: an `NSServices` entry of its
    /// `Info.plist`.
    public struct Service: Equatable, Sendable {
        /// The providing application's identifier.
        public var application: String
        /// What the menu item says: `NSMenuItem`'s `default`, which may be
        /// `Submenu/Item`.
        public var title: String
        /// `NSMessage`: what the provider is asked to do.
        public var message: String
        public var sendTypes: [String]
        public var returnTypes: [String]
        public var keyEquivalent: String
        public var userData: String
        /// `NSTimeout`, in milliseconds; 0 for the default.
        public var timeout: Int

        public init(application: String, title: String, message: String, sendTypes: [String] = [],
                    returnTypes: [String] = [], keyEquivalent: String = "", userData: String = "", timeout: Int = 0) {
            self.application = application; self.title = title; self.message = message
            self.sendTypes = sendTypes; self.returnTypes = returnTypes; self.keyEquivalent = keyEquivalent
            self.userData = userData; self.timeout = timeout
        }
    }

    /// Most services one application declares, types one service names, and the
    /// longest a name or title may be.
    public static let maxServicesPerApplication = 32
    public static let maxServiceTypes = 16
    public static let maxServiceText = 256
    /// More services than a "services" ever goes through.
    public static let maxServices = 4096

    // MARK: - Requests

    public static func encode(_ request: Request) throws(IPCError) -> Msg {
        var m = Msg()
        switch request {
        case .identify(let pid):
            m.set("method", "identify")
            m.set("pid", UInt64(max(pid, 0)))
        case .identifyAll(let pids):
            m.set("method", "identify-all")
            guard !pids.isEmpty, pids.count <= maxProcesses else { throw .tooLarge(pids.count) }
            for (n, pid) in pids.enumerated() { m.set("pid\(n)", UInt64(max(pid, 0))) }
        case .handler(let file):
            m.set("method", "handler")
            m.set("file", try checked(file))
        case .scheme(let scheme):
            m.set("method", "scheme")
            m.set("scheme", try checkedScheme(scheme))
        case .list(let offset):
            m.set("method", "list")
            m.set("offset", UInt64(max(offset, 0)))
        case .services(let offset):
            m.set("method", "services")
            m.set("offset", UInt64(max(offset, 0)))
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
        func process(_ field: String) throws(IPCError) -> Int32 {
            guard let pid = m.uint64(field), pid > 0, pid <= Int32.max else { throw .malformed("not a process") }
            return Int32(pid)
        }
        if m.string("method") == "identify" { return .identify(pid: try process("pid")) }
        if m.string("method") == "identify-all" {
            var pids: [Int32] = []
            while m.has("pid\(pids.count)") {
                guard pids.count < maxProcesses else { throw .tooLarge(pids.count + 1) }
                pids.append(try process("pid\(pids.count)"))
            }
            guard !pids.isEmpty else { throw .malformed("a request about no process") }
            return .identifyAll(pids)
        }
        if m.string("method") == "handler" {
            guard let file = m.string("file") else { throw .malformed("a request about no file") }
            return .handler(try checked(file))
        }
        if m.string("method") == "scheme" {
            guard let scheme = m.string("scheme") else { throw .malformed("a request about no scheme") }
            return .scheme(try checkedScheme(scheme))
        }
        if m.string("method") == "services" {
            guard let offset = m.uint64("offset"), offset <= UInt64(maxServices) else {
                throw .malformed("a list from nowhere")
            }
            return .services(offset: Int(offset))
        }
        if m.string("method") == "list" {
            guard let offset = m.uint64("offset"), offset <= UInt64(maxApplications) else {
                throw .malformed("a list from nowhere")
            }
            return .list(offset: Int(offset))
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

    /// A URI scheme as RFC 3986 has it, up to 32 bytes, in lower case.
    private static func checkedScheme(_ s: String) throws(IPCError) -> String {
        let b = Array(s.utf8)
        guard (1...32).contains(b.count), (0x61...0x7A).contains(b[0]),
              b.allSatisfy({ (0x61...0x7A).contains($0) || (0x30...0x39).contains($0) || $0 == 0x2B || $0 == 0x2D || $0 == 0x2E })
        else { throw .malformed("not a scheme") }
        return s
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

    /// The reply to "identify-all": `known` says what each process is, asked
    /// in order until the reply is full.
    public static func identified(_ pids: [Int32], by known: (Int32) -> Application?) throws(IPCError) -> Msg {
        var m = Msg()
        m.set("ok", true)
        var used = 0, answered = 0
        for (n, pid) in pids.enumerated() {
            if let application = known(pid) {
                let packed = try found(application).pack()
                if used > 0, used + packed.count > maxIdentifiedBytes { break }
                used += packed.count
                m.set("app\(n)", bytes: packed)
            }
            answered = n + 1
        }
        m.set("answered", UInt64(answered))
        return m
    }

    /// The reply to "list": `applications` from `offset`, until the reply is
    /// full.
    public static func listed(_ applications: [Application], from offset: Int) throws(IPCError) -> Msg {
        var m = Msg()
        m.set("ok", true)
        var used = 0, count = 0
        for application in applications.prefix(maxApplications).dropFirst(offset) {
            let packed = try found(application).pack()
            if used > 0, used + packed.count > maxIdentifiedBytes { break }
            used += packed.count
            m.set("app\(count)", bytes: packed)
            count += 1
        }
        m.set("more", offset + count < min(applications.count, maxApplications))
        return m
    }

    /// The reply to "services": `services` from `offset`, until the reply is full.
    public static func serviceList(_ services: [Service], from offset: Int) throws(IPCError) -> Msg {
        var m = Msg()
        m.set("ok", true)
        var used = 0, count = 0
        for service in services.prefix(maxServices).dropFirst(offset) {
            let packed = try pack(service).pack()
            if used > 0, used + packed.count > maxIdentifiedBytes { break }
            used += packed.count
            m.set("svc\(count)", bytes: packed)
            count += 1
        }
        m.set("more", offset + count < min(services.count, maxServices))
        return m
    }

    private static func pack(_ s: Service) -> Msg {
        var m = Msg()
        m.set("application", s.application)
        m.set("title", s.title)
        m.set("message", s.message)
        m.set("send", s.sendTypes.joined(separator: "\n"))
        m.set("return", s.returnTypes.joined(separator: "\n"))
        m.set("key", s.keyEquivalent)
        m.set("userdata", s.userData)
        m.set("timeout", UInt64(max(s.timeout, 0)))
        return m
    }

    private static func service(_ m: Msg) -> Service? {
        guard let application = m.string("application"), let title = m.string("title"),
              let message = m.string("message") else { return nil }
        func types(_ f: String) -> [String] { (m.string(f) ?? "").split(separator: "\n").map(String.init) }
        return Service(application: application, title: title, message: message, sendTypes: types("send"),
                       returnTypes: types("return"), keyEquivalent: m.string("key") ?? "",
                       userData: m.string("userdata") ?? "", timeout: Int(m.uint64("timeout") ?? 0))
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

    /// What each of `pids` is, leaving out those `lsd` knows no application
    /// for. The whole of it takes `timeout` seconds at most; a caller that
    /// waits for it on its main thread says how few.
    public static func identify(pids: [Int32], timeout: Double = timeout) throws(Failure) -> [Int32: Application] {
        var known: [Int32: Application] = [:]
        var rest = pids.filter { $0 > 0 }[...]
        let deadline = monotonic() + timeout
        while !rest.isEmpty {
            let left = deadline - monotonic()
            guard left > 0 else { throw .unreachable(.system(SystemError("identify", errno: ETIMEDOUT))) }
            let asked = Array(rest.prefix(maxProcesses))
            let reply = try call(.identifyAll(asked), timeout: left)
            guard let answered = reply.uint64("answered"), answered > 0, answered <= asked.count else {
                throw .unreachable(.malformed("lsd's reply answers nothing"))
            }
            for n in 0..<Int(answered) {
                guard let bytes = reply.bytes("app\(n)") else { continue }
                let one: Msg
                do { one = try Msg.unpack(bytes) } catch { throw .unreachable(error) }
                known[asked[n]] = try application(one)
            }
            rest = rest.dropFirst(Int(answered))
        }
        return known
    }

    /// The application that opens the file at `path`.
    public static func handler(of path: String) throws(Failure) -> Application {
        try application(try call(.handler(path)))
    }

    /// The application that opens URLs of `scheme`.
    public static func handler(ofScheme scheme: String) throws(Failure) -> Application {
        try application(try call(.scheme(scheme)))
    }

    /// Every application there is to open.
    public static func applications() throws(Failure) -> [Application] {
        var all: [Application] = []
        var more = true
        while more, all.count < maxApplications {
            let reply = try call(.list(offset: all.count))
            var count = 0
            while let bytes = reply.bytes("app\(count)") {
                let one: Msg
                do { one = try Msg.unpack(bytes) } catch { throw .unreachable(error) }
                all.append(try application(one))
                count += 1
            }
            more = reply.bool("more") == true && count > 0
        }
        return all
    }

    /// Every service every application declares.
    public static func services(timeout: Double = timeout) throws(Failure) -> [Service] {
        var all: [Service] = []
        var more = true
        while more, all.count < maxServices {
            let reply = try call(.services(offset: all.count), timeout: timeout)
            var count = 0
            while let bytes = reply.bytes("svc\(count)") {
                let one: Msg
                do { one = try Msg.unpack(bytes) } catch { throw .unreachable(error) }
                if let s = service(one) { all.append(s) }
                count += 1
            }
            more = reply.bool("more") == true && count > 0
        }
        return all
    }

    private static func monotonic() -> Double {
        var time = timespec()
        unsafe clock_gettime(CLOCK_MONOTONIC, &time)
        return Double(time.tv_sec) + Double(time.tv_nsec) / 1e9
    }

    private static func application(_ reply: Msg) throws(Failure) -> Application {
        guard let identifier = reply.string("identifier"), let name = reply.string("name"),
              let path = reply.string("path") else {
            throw .unreachable(.malformed("lsd's reply names no application"))
        }
        return Application(identifier: identifier, name: name, path: path, icon: reply.string("icon") ?? "",
                           isAccessory: reply.bool("accessory") ?? false)
    }

    private static func call(_ request: Request, timeout: Double = timeout) throws(Failure) -> Msg {
        var reply: Msg
        do throws(IPCError) {
            let message = try encode(request)
            // `release()` and an explicit close: an OwnedFD is closed after its last use, before the call that takes `.raw`.
            let fd = try Bootstrap.lookUp(serviceName).release()
            defer { close(fd) }
            Bootstrap.applyTimeouts(fd, seconds: timeout)
            try IPC.send(message, on: fd)
            reply = try IPC.receive(on: fd)
        } catch {
            throw .unreachable(error)
        }
        reply.closeFDs()
        guard reply.bool("ok") == true else { throw .refused(reply.string("error") ?? "refused") }
        return reply
    }
}
