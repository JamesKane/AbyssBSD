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

    func activateFinder() {
        guard let own else {
            wanted = true
            return
        }
        client.activate(app: own)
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
    let system = LocalSystem(places: Places(home: home, userName: name))
    // Applications are started by lsd, never by the Finder; off the main
    // thread, which a slow lsd mustn't stop.
    system.opener = { item in
        guard item.kind == .application, let path = item.path.exactString else {
            trace("can't open \(item.displayName) yet")
            return
        }
        trace("opens \(item.displayName)")
        Thread.detachNewThread {
            do { _ = try LaunchWire.launch(.path(path)) } catch { say("\(path): \(error)") }
        }
    }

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

    let registration: Bootstrap.Registration
    do { registration = try Bootstrap.checkIn(serviceName) } catch {
        say("check in \(serviceName): \(error)")
        exit(1)
    }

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
                                                exclusiveZone: -1, keyboard: .never, name: "desktop")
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
