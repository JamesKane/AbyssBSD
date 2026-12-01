// SPDX-License-Identifier: BSD-2-Clause
//
// The Finder (PHASE4 S5.6). loginwindow starts it from `Finder.app` as a
// shell process and a service (`--shell-service com.otorongo.Finder=PATH`).
//
// **Two connections** (Proposed). Its windows are on the ordinary one, so
// that it is an application like any other. The desktop's surface, behind
// everything, and the requests only the shell may make are on the privileged
// one loginwindow handed over. With none (run by hand in a session), it has
// its windows and no desktop.
//
// With OTO_FINDER_TRACE=1 it writes a line to standard output for each
// change, for the smoke run.

import Foundation
@_spi(Otorongo) import AppKit
import WaylandClient
@_spi(Otorongo) import OtoIPC
@_spi(Otorongo) import OtoPlatform
import FinderCore

#if canImport(Glibc)
import Glibc
#endif

let serviceName = "com.otorongo.Finder"

func say(_ line: String) {
    FileHandle.standardError.write(Data("Finder: \(line)\n".utf8))
}

let tracing = ProcessInfo.processInfo.environment["OTO_FINDER_TRACE"] == "1"
@Sendable func trace(_ line: String) {
    if tracing { FileHandle.standardOutput.write(Data("finder: \(line)\n".utf8)) }
}

/// The privileged connection's descriptor, taken out of the environment
/// before anything connects: `AppKit` would otherwise talk over it.
func takePrivilegedConnection() -> Int32? {
    guard let value = getenv("WAYLAND_SOCKET").map({ String(cString: $0) }) else { return nil }
    unsetenv("WAYLAND_SOCKET")
    guard let descriptor = Int32(value), descriptor > 2, fcntl(descriptor, F_SETFD, FD_CLOEXEC) == 0 else { return nil }
    return descriptor
}

/// Bringing the Finder forward, over the shell's connection. The
/// WindowServer knows it as the application whose process is this one.
@MainActor final class ShellLink: FinderShell {
    private let client: ShellClient
    private var own: UInt32?
    /// The applications by their processes.
    private var applications: [ShellApplication] = []
    /// The person asked for it before the WindowServer had named it.
    private var wanted = false

    init(_ client: ShellClient) {
        self.client = client
        client.onFocus = { [weak self] focus in
            MainActor.assumeIsolated { if focus.app == 0 { self?.takeEmptyFront() } }
        }
        _ = client.watch { [weak self] applications in
            MainActor.assumeIsolated { self?.listed(applications) }
        }
    }

    private func listed(_ applications: [ShellApplication]) {
        self.applications = applications
        let known = own != nil
        own = applications.first { $0.processID == getpid() }?.app
        guard own != nil else { return }
        if wanted {
            wanted = false
            activateFinder()
        } else if !known {
            takeEmptyFront()
        }
    }

    /// With nothing in front, the Finder is. Asked as any application asks,
    /// which the WindowServer grants only while nothing is: what this
    /// connection last heard may be old by the time a request arrives.
    private func takeEmptyFront() {
        if (client.front?.app ?? 0) == 0 { NSApplication.shared._backend._requestActivation() }
    }

    /// Bring the application whose process is `process` forward, if it is
    /// listed (one just started comes forward with its first window).
    func activate(process: Int32) {
        if let there = applications.first(where: { $0.processID == process }) { client.activate(app: there.app) }
    }

    /// Whether the Finder was asked to come forward: not when it is.
    @discardableResult
    func activateFinder() -> Bool {
        guard let own else {
            wanted = true
            return true
        }
        // Already in front, asking would take the keyboard from the desktop,
        // just clicked, and give it to a window.
        guard client.front?.app != own else { return false }
        client.activate(app: own)
        return true
    }
}

@MainActor func run() -> Never {
    let privileged = takePrivilegedConnection()
    let app = NSApplication.shared
    guard let provider = app._backend as? WaylandBackendProvider else {
        say("no Wayland compositor answered")
        exit(1)
    }
    provider.display.onDisconnect = { exit(0) }

    let environment = ProcessInfo.processInfo.environment
    guard let home = environment["HOME"].flatMap(FilePath.init(_:)) else {
        say("no home folder")
        exit(1)
    }
    let account = getpwuid(getuid()).map { String(cString: $0.pointee.pw_gecos) } ?? ""
    let name = account.split(separator: ",").first.map(String.init) ?? environment["USER"] ?? ""
    // The Trash, with those of the other volumes that are mounted.
    let volumes: @Sendable () -> [FilePath] = {
        Platform.mountPoints().compactMap { FilePath(bytes: $0) }
    }
    guard let trash = Trash(environment: environment, volumes: volumes) else {
        say("no home folder")
        exit(1)
    }
    do { try trash.prepare() } catch { say("the Trash: \(error)") }
    let system = LocalSystem(places: Places(home: home, userName: name), trash: trash)
    var link: ShellLink?
    var desktopProvider: WaylandBackendProvider?
    if let privileged {
        guard let display = Display(fileDescriptor: privileged), let client = display.bindShell() else {
            say("the privileged connection offers no otorongo_shell_v1")
            exit(1)
        }
        display.onDisconnect = { exit(0) }
        let second = WaylandBackendProvider(secondary: display)
        app._addBackend(second)
        desktopProvider = second
        link = ShellLink(client)
    }

    // Opening goes through the workspace, which starts nothing itself (lsd
    // does) and tells an application already running; the shell then brings
    // that one forward.
    system.opener = { [weak link] item in
        guard let path = item.path.exactString else { return say("\(item.displayName): its name isn't text") }
        // A pipe, a socket or a device is given to nothing.
        guard item.kind != .special else { return trace("nothing opens \(item.displayName)") }
        trace("opens \(item.displayName)")
        // On the Finder's own thread, whose run loop `link` is for.
        nonisolated(unsafe) let loop = RunLoop.current
        nonisolated(unsafe) weak let shell = link
        let forward: @Sendable (Int32) -> Void = { process in
            loop.add(Timer(timeInterval: 0, repeats: false) { _ in
                MainActor.assumeIsolated { shell?.activate(process: process) }
            }, forMode: .common)
        }
        let isApplication = item.kind == .application, name = item.displayName
        // Off this thread: what asks `lsd` waits for it, and a hung `lsd`
        // mustn't stop the Finder. (The workspace's listing was started on
        // it, below.)
        Thread.detachNewThread {
            let url = URL(fileURLWithPath: path)
            let workspace = NSWorkspace.shared
            if isApplication {
                workspace.openApplication(at: url, configuration: NSWorkspace.OpenConfiguration()) {
                    application, error in
                    guard let process = application?.processIdentifier else {
                        return say("\(path): \(error?.localizedDescription ?? "not opened")")
                    }
                    forward(process)
                }
                return
            }
            // What opens it, asked once, to bring it forward if it runs (a
            // port too, which has no bundle to be known by).
            let handler = try? LaunchWire.handler(of: path)
            guard workspace.open(url) else { return trace("nothing opens \(name)") }
            if let handler, let running = workspace.runningApplications
                .first(where: { $0.bundleIdentifier == handler.identifier }) {
                forward(running.processIdentifier)
            }
        }
    }
    system.listPorts = {
        guard let all = try? LaunchWire.applications() else { return nil }
        return all.compactMap { application in
            guard application.path.hasSuffix(".desktop"), let path = FilePath(application.path) else { return nil }
            return PortApplication(name: application.name, path: path)
        }
    }

    let registration: Bootstrap.Registration
    do { registration = try Bootstrap.checkIn(serviceName) } catch {
        say("check in \(serviceName): \(error)")
        exit(1)
    }

    // What runs is listed from the start, on this thread.
    _ = NSWorkspace.shared.runningApplications

    let finder = FinderApp(system: system, shell: link)
    finder.trace = trace
    app.delegate = finder
    app.finishLaunching()
    trace("ready")

    if let desktopProvider {
        let size = NSSize(width: 1024, height: 768)
        let window = NSWindow(contentRect: NSRect(origin: .zero, size: size), styleMask: [],
                              backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        window._use(desktopProvider)
        // Behind everything, over the whole display.
        window._layerPlacement = LayerPlacement(level: .background, edges: [.top, .bottom, .left, .right],
                                                exclusiveZone: -1, keyboard: .onDemand, name: "desktop")
        let view = DesktopView(frame: NSRect(origin: .zero, size: size))
        view.autoresizingMask = [.width, .height]
        window.contentView = view
        finder.show(desktop: view)
        window.orderFront(nil)
        trace("desktop \(view.entries.map(\.name).joined(separator: " | "))")
    }
    finder.startWatching()

    withExtendedLifetime((registration, link, finder)) { app.run() }
    exit(0)
}

MainActor.assumeIsolated { run() }
