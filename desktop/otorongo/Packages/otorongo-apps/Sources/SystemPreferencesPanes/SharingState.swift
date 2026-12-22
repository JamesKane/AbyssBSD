// SPDX-License-Identifier: BSD-2-Clause
//
// What the Sharing pane shows of the system as it is: whether Remote Login is
// on, and what a person at another computer needs to use it. Read with base's
// own tools, which answer any user.

import Foundation
@_spi(Otorongo) import OtoPlatform

public struct SharingState: Equatable, Sendable {
    public var remoteLogin = false
    /// This computer's address on the network, if it has one.
    public var address: String?
    /// The fingerprint `ssh` shows at the first connection.
    public var fingerprint: String?
    public init(remoteLogin: Bool = false, address: String? = nil, fingerprint: String? = nil) {
        self.remoteLogin = remoteLogin
        self.address = address
        self.fingerprint = fingerprint
    }

    /// The first address in `ifconfig -a inet`'s output that others can reach.
    static func address(ifconfig text: String) -> String? {
        for line in text.split(separator: "\n") {
            let words = line.split(whereSeparator: { $0 == " " || $0 == "\t" })
            if words.count >= 2, words[0] == "inet", !words[1].hasPrefix("127."), words[1] != "0.0.0.0" { return String(words[1]) }
        }
        return nil
    }

    /// The fingerprint in `ssh-keygen -l`'s line: its bits, the fingerprint, a comment, the type.
    static func fingerprint(sshKeygen text: String) -> String? {
        let words = text.split(whereSeparator: { $0 == " " || $0 == "\n" })
        return words.count >= 2 && words[1].hasPrefix("SHA256:") ? String(words[1]) : nil
    }
}

/// How the pane reads the state; a test supplies its own.
public protocol SharingReading {
    func read() -> SharingState
}

public struct SystemSharing: SharingReading {
    public init() {}
    public func read() -> SharingState {
        #if os(Linux)
        return SharingState()
        #else
        guard Spawn.run(["/usr/sbin/service", "sshd", "enabled"]).succeeded else { return SharingState() }
        return SharingState(
            remoteLogin: true,
            address: SharingState.address(ifconfig: Spawn.run(["/sbin/ifconfig", "-a", "inet"]).stdoutText),
            fingerprint: SharingState.fingerprint(
                sshKeygen: Spawn.run(["/usr/bin/ssh-keygen", "-lf", "/etc/ssh/ssh_host_ed25519_key.pub"]).stdoutText))
        #endif
    }
}
