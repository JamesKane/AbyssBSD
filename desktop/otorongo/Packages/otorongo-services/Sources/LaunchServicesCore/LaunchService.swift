// SPDX-License-Identifier: BSD-2-Clause
//
// What `lsd` does with a request (PHASE4 S3.3). The caller has been checked:
// only the session's user reaches here.

@_spi(Otorongo) import OtoIPC
@_spi(Otorongo) import OtoPlatform

package struct LaunchService: Sendable {
    package var index: ApplicationIndex
    package var launcher: Launcher

    /// What this launcher started, by process: for programs whose
    /// executable says nothing (a script's is its shell).
    private var started: [Int32: Application] = [:]

    package init(index: ApplicationIndex, launcher: Launcher) {
        self.index = index
        self.launcher = launcher
    }

    package mutating func reply(to message: Msg) -> Msg {
        let request: LaunchWire.Request
        do { request = try LaunchWire.decodeRequest(message) } catch { return LaunchWire.refusal("\(error)") }
        switch request {
        case .identifyAll(let pids):
            // The folders are read again once at most, however many are new.
            var mayScan = true
            do throws(IPCError) {
                return try LaunchWire.identified(pids) { pid in
                    application(runningAs: pid, scanning: &mayScan).map(Self.description)
                }
            } catch {
                return LaunchWire.refusal("\(error)")
            }
        case .handler(let file):
            if let app = index.application(opening: file), Self.isStillThere(app) {
                return LaunchWire.found(Self.description(app))
            }
            index.scan()
            guard let app = index.application(opening: file) else {
                return LaunchWire.refusal("no application opens it")
            }
            return LaunchWire.found(Self.description(app))
        case .scheme(let scheme):
            if let app = index.application(handlingScheme: scheme), Self.isStillThere(app) {
                return LaunchWire.found(Self.description(app))
            }
            index.scan()
            guard let app = index.application(handlingScheme: scheme) else {
                return LaunchWire.refusal("no application opens \(scheme): links")
            }
            return LaunchWire.found(Self.description(app))
        case .list(let offset):
            // Read afresh at the first page: what has been installed since.
            if offset == 0 { index.scan() }
            do throws(IPCError) {
                return try LaunchWire.listed(index.applications.map(Self.description), from: offset)
            } catch {
                return LaunchWire.refusal("\(error)")
            }
        case .services(let offset):
            if offset == 0 { index.scan() }
            do throws(IPCError) {
                return try LaunchWire.serviceList(index.applications.flatMap(\.services), from: offset)
            } catch {
                return LaunchWire.refusal("\(error)")
            }
        case .identify(let pid):
            var mayScan = true
            guard let app = application(runningAs: pid, scanning: &mayScan) else { return LaunchWire.refusal("no application is known by it") }
            return LaunchWire.found(Self.description(app))
        case .find(let target):
            guard let app = application(target) else { return LaunchWire.refusal("there is no such application") }
            return LaunchWire.found(Self.description(app))
        case .launch(let target, let files):
            guard let app = application(target) else { return LaunchWire.refusal("there is no such application") }
            do {
                // What has ended is forgotten: its number comes round again.
                started = started.filter { Platform.executable(of: $0.key) != nil }
                let pids = try launcher.launch(app, files: files)
                for pid in pids { started[pid] = app }
                return LaunchWire.launched(pids)
            } catch {
                return LaunchWire.refusal("\(app.name): \(error)")
            }
        }
    }

    /// The most of a name sent: a bundle's or an entry's may be as long as
    /// its file, and one such would make a reply too big for its record.
    private static let maxNameCharacters = 256

    private static func description(_ app: Application) -> LaunchWire.Application {
        .init(identifier: String(app.identifier.prefix(maxNameCharacters)),
              name: String(app.name.prefix(maxNameCharacters)), path: app.path,
              icon: app.icon.utf8.count <= LaunchWire.maxTextBytes ? app.icon : "",
              isAccessory: app.isAccessory)
    }

    /// Which application process `pid` is: by its executable, else by what
    /// was started as it. (A process's number is used again once it has
    /// gone, so the executable comes first.)
    private mutating func application(runningAs pid: Int32, scanning mayScan: inout Bool) -> Application? {
        guard pid > 0, let executable = Platform.executable(of: pid) else {
            started[pid] = nil
            return nil
        }
        if let app = index.application(executable: executable) { return app }
        if let app = started[pid] { return app }
        guard mayScan else { return nil }
        mayScan = false
        index.scan()
        return index.application(executable: executable)
    }

    /// A bundle named by its path needn't be in the index. For the others,
    /// the folders are read again when what is known doesn't answer: an
    /// application just installed is found. A port's path (its desktop
    /// entry, which `lsd` gives out) is taken only when indexed: any other
    /// entry could name any command.
    private mutating func application(_ target: LaunchWire.Target) -> Application? {
        if case .path(let path) = target, path.hasSuffix(".app") { return Application.bundle(at: path) }
        func known() -> Application? {
            switch target {
            case .identifier(let id): index.application(identifier: id)
            case .name(let name): index.application(named: name)
            case .path(let path): index.applications.first { $0.path == path }
            }
        }
        if let app = known(), Self.isStillThere(app) { return app }
        index.scan()
        return known()
    }

    private static func isStillThere(_ app: Application) -> Bool {
        switch app.program {
        case .executable(let path): Application.isExecutableFile(path)
        case .entry: Application.contents(of: app.path, limit: DesktopEntry.maxBytes) != nil
        }
    }
}
