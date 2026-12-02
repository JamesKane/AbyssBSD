// SPDX-License-Identifier: BSD-2-Clause
//
// A connection that isn't a compositor: `Display` answers nil, and does not
// take the connection down twice.

import Foundation
import Testing
#if canImport(CoreFoundation)
import CoreFoundation
#endif
@testable import WaylandClient

#if canImport(Glibc)
import Glibc
#endif

#if os(Linux)
private let streamSocket = Int32(SOCK_STREAM.rawValue)
private let shutdownBoth = Int32(SHUT_RDWR)
#else
private let streamSocket = SOCK_STREAM
private let shutdownBoth = Int32(SHUT_RDWR.rawValue)
#endif

/// A socket that accepts and hangs up: a peer that speaks no Wayland, so
/// that none of the globals `Display` needs is ever offered.
private final class HangUp: @unchecked Sendable {
    let path: String
    private let listener: Int32
    private let thread: Thread

    init?() {
        let base = ProcessInfo.processInfo.environment["XDG_RUNTIME_DIR"].flatMap { $0.utf8.count < 40 ? $0 : nil } ?? "/tmp"
        let name = "\(base)/oto-hu-\(getpid())-\(UInt32.random(in: 0..<UInt32.max))"
        let fd = socket(AF_UNIX, streamSocket, 0)
        guard fd >= 0 else { return nil }
        var address = sockaddr_un()
        address.sun_family = sa_family_t(AF_UNIX)
        withUnsafeMutableBytes(of: &address.sun_path) { buffer in
            for (i, byte) in name.utf8.enumerated() where i < buffer.count - 1 { buffer[i] = byte }
        }
        let bound = withUnsafePointer(to: &address) {
            $0.withMemoryRebound(to: sockaddr.self, capacity: 1) { bind(fd, $0, socklen_t(MemoryLayout<sockaddr_un>.size)) }
        }
        guard bound == 0, listen(fd, 4) == 0 else { close(fd); return nil }
        path = name
        listener = fd
        thread = Thread {
            while true {
                let client = accept(fd, nil, nil)
                if client < 0 { return }
                close(client)
            }
        }
        thread.start()
    }

    deinit {
        shutdown(listener, shutdownBoth)
        close(listener)
        unlink(path)
    }
}

@Suite struct DisplayFailureTests {
    /// It said nil, and went on: the failed connection was taken down once
    /// (a second `wl_display_disconnect` frees what is already freed).
    @Test func aPeerThatOffersNothingGivesNilAndNoCrash() throws {
        let peer = try #require(HangUp())
        #expect(Display(socket: peer.path) == nil)
        // And again: nothing was left damaged.
        #expect(Display(socket: peer.path) == nil)
    }
}

@Suite struct DisplayLifetimeTests {
    /// A display attached to the run loop is let go of with its last
    /// reference: the loop's source and observer don't hold it.
    @Test(.enabled(if: WindowServerFixture.available))
    func anAttachedDisplayIsFreedWithItsLastReference() throws {
        let server = try #require(RunningWindowServer())
        weak var gone: Display?
        var observer: AnyObject?
        do {
            let display = try #require(Display(socket: server.socketPath))
            display.attachToMainRunLoop()
            gone = display
            observer = display.observerForTesting
            #expect(gone != nil)
        }
        #expect(gone == nil, "the run loop's source or observer kept it alive")
        #if canImport(CoreFoundation)
        if let observer {
            #expect(!CFRunLoopObserverIsValid(unsafeBitCast(observer, to: CFRunLoopObserver.self)), "the observer outlived its display")
        }
        #endif
    }
}
