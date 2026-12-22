// SPDX-License-Identifier: BSD-2-Clause
//
// The settings that live in rc.conf(5): what `settings-helper` runs for them,
// sysrc(8) and service(8), with arguments made here and never by a caller. A
// setting holds now and after a restart, or the request fails.

import Foundation

public struct RCSettings: Sendable {
    /// Runs a program to its end: its exit code and what it printed.
    public var run: @Sendable ([String]) -> (code: Int32, output: String)

    public init(run: @escaping @Sendable ([String]) -> (code: Int32, output: String)) { self.run = run }

    public struct Failed: Error, CustomStringConvertible {
        public var description: String
    }

    static let sysrc = "/usr/sbin/sysrc", service = "/usr/sbin/service"

    /// Remote Login: sshd(8), whose first start also makes the computer's keys.
    public func setRemoteLogin(_ on: Bool) throws {
        let before = run([Self.sysrc, "-n", "sshd_enable"])
        try must([Self.sysrc, "sshd_enable=" + (on ? "YES" : "NO")])
        // `one`: whatever rc.conf says, which has just changed.
        let running = run([Self.service, "sshd", "onestatus"]).code == 0
        guard running != on else { return }
        do { try must([Self.service, "sshd", on ? "onestart" : "onestop"]) } catch {
            // Not left to happen at the next start, when the person was told it failed.
            let value = before.output.trimmingCharacters(in: .whitespacesAndNewlines).uppercased() == "YES" ? "YES" : "NO"
            _ = run([Self.sysrc, "sshd_enable=" + value])
            throw error
        }
    }

    /// The name the next start gives the computer. The plan's decoder has checked it (letters, digits, `-` and `.`).
    public func keepHostName(_ name: String) throws { try must([Self.sysrc, "hostname=" + name]) }

    private func must(_ argv: [String]) throws {
        let r = run(argv)
        guard r.code == 0 else {
            let last = r.output.split(separator: "\n").last.map(String.init) ?? "exit \(r.code)"
            throw Failed(description: "\(argv[0].split(separator: "/").last ?? ""): \(last)")
        }
    }
}
