// SPDX-License-Identifier: BSD-2-Clause
//
// How the window reaches `abyss-install --serve` (docs/system/installer.md §4.6):
// one connection a request, frames on a stream, answers until a final one.
// The window asks off the main thread; tests and the scene tool answer with a
// recording instead.

import Foundation
import InstallKit
@_spi(Otorongo) import OtoIPC
@_spi(Otorongo) import OtoPlatform

/// Who answers the window's requests.
public protocol InstallerService: Sendable {
    /// Send `request` and hand each answer to `each`, the last a final one.
    /// Blocks until then; the window calls it off the main thread.
    func ask(_ request: Request, each: @Sendable (Event) -> Void)
}

/// The root service, on its socket.
public struct SocketService: InstallerService {
    public static let defaultPath = "/var/run/abyss-install.sock"
    public let path: String
    public init(path: String = ProcessInfo.processInfo.environment["ABYSS_INSTALL_SOCKET"] ?? defaultPath) {
        self.path = path
    }

    public func ask(_ request: Request, each: @Sendable (Event) -> Void) {
        // The raw descriptor, closed here: an `OwnedFD` bound this way was closed by
        // the release build right after `connect`, before the first send.
        let sock: Int32
        do { sock = try IPC.connect(path: path, transport: .stream).release() } catch {
            return each(.refused("The installer service is not running (\(path)): \(error)."))
        }
        defer { close(sock) }
        do {
            try UnixSocket.sendAll(sock, frame(try request.encoded()))
            while true {
                let n = try frameLength(try UnixSocket.readExactly(sock, 4))
                let e = try Event(decoding: n == 0 ? [] : try UnixSocket.readExactly(sock, n))
                each(e)
                if e.isFinal { return }
            }
        } catch {
            each(.refused("The installer service stopped answering: \(error)."))
        }
    }
}

/// Answers from a recording: the facts, and an install that runs the steps it
/// is given at once. For tests and the scene tool.
public struct RecordedService: InstallerService {
    public var facts: MachineFacts
    /// The purposes an install reports, in order.
    public var steps: [String]
    /// When set, `check` and `install` are refused with it.
    public var refusal: String?

    public init(facts: MachineFacts, steps: [String] = ["create the partition table", "copy the system"],
                refusal: String? = nil) {
        self.facts = facts; self.steps = steps; self.refusal = refusal
    }

    public func ask(_ request: Request, each: @Sendable (Event) -> Void) {
        switch request {
        case .machine: each(.machine(facts))
        case .check: each(refusal.map(Event.refused) ?? .steps(steps))
        case .install(let plan):
            if let refusal { return each(.refused(refusal)) }
            for (i, s) in steps.enumerated() { each(.step(index: i, count: steps.count, purpose: s)) }
            each(.done(device: plan.disk.device))
        case .restart: each(.restarting)
        }
    }
}

extension MachineFacts {
    /// The installer case's machine (QEMU): the medium on USB, a blank NVMe disk,
    /// and a disk with an earlier system on it. The scene tool and tests show it.
    public static let sample = MachineFacts(
        disks: [
            DiskFacts(device: "da0", serial: "abyssstick", model: "QEMU QEMU HARDDISK", bytes: 6_000_000_000,
                      contents: [ErasedPartition(index: 1, type: "efi", label: "stickefi"),
                                 ErasedPartition(index: 2, type: "freebsd-ufs", label: "stickroot")],
                      unavailable: "da0 holds the system that is running this installer."),
            DiskFacts(device: "nda0", serial: "abyssown", model: "QEMU NVMe Ctrl", bytes: 16 << 30, contents: [],
                      unavailable: nil),
            DiskFacts(device: "ada0", serial: "BTDA3330088F2403GN", model: "INTEL SSDSC2BW240A4",
                      bytes: 240_057_409_536,
                      contents: [ErasedPartition(index: 1, type: "efi", label: "efi"),
                                 ErasedPartition(index: 2, type: "freebsd-ufs", label: "rootfs")],
                      unavailable: nil),
        ],
        keymaps: ["fr", "uk", "us"], timezones: ["America/Chicago", "Europe/London", "UTC"],
        desktops: [.otorongo, .sway, .none], layouts: [.ufs, .zfs, .encryptedZfs])
}
