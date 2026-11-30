// SPDX-License-Identifier: BSD-2-Clause
//
// What `lsd` does with a request (PHASE4 S3.3). The caller has been checked:
// only the session's user reaches here.

@_spi(Otorongo) import OtoIPC

package struct LaunchService: Sendable {
    package var index: ApplicationIndex
    package var launcher: Launcher

    package init(index: ApplicationIndex, launcher: Launcher) {
        self.index = index
        self.launcher = launcher
    }

    package mutating func reply(to message: Msg) -> Msg {
        let request: LaunchWire.Request
        do { request = try LaunchWire.decodeRequest(message) } catch { return LaunchWire.refusal("\(error)") }
        switch request {
        case .find(let target):
            guard let app = application(target) else { return LaunchWire.refusal("there is no such application") }
            return LaunchWire.found(.init(identifier: app.identifier, name: app.name, path: app.path,
                                          icon: app.icon, isAccessory: app.isAccessory))
        case .launch(let target, let files):
            guard let app = application(target) else { return LaunchWire.refusal("there is no such application") }
            do { return LaunchWire.launched(try launcher.launch(app, files: files)) } catch {
                return LaunchWire.refusal("\(app.name): \(error)")
            }
        }
    }

    /// A bundle named by its path needn't be in the index. For the others,
    /// the folders are read again when what is known doesn't answer: an
    /// application just installed is found.
    private mutating func application(_ target: LaunchWire.Target) -> Application? {
        if case .path(let path) = target { return Application.bundle(at: path) }
        func known() -> Application? {
            switch target {
            case .identifier(let id): index.application(identifier: id)
            case .name(let name): index.application(named: name)
            case .path: nil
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
