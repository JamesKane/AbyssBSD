// SPDX-License-Identifier: BSD-2-Clause
//
// PAM itself is not run here (a refusal is delayed by design, and a test must not take a second): only the
// answer for a system that has none, and that nothing is left open.

import Foundation
import Testing
@_spi(Otorongo) import OtoPlatform

@Suite struct PAMTests {
    @Test func aMissingLibraryIsUnavailableNotRejected() {
        let r = PAM.authenticate(user: "nobody", password: "x", library: "/nonexistent/libpam-not-here.so")
        #expect(r == .unavailable("PAM is not available"))
    }

    @Test func aLibraryWithoutPAMsCallsIsIncomplete() {
        // libc is there and has no pam_start.
        let r = PAM.authenticate(user: "nobody", password: "x", library: "libc.so.6")
        #expect(r == .unavailable("PAM is not complete") || r == .unavailable("PAM is not available"))
    }

    @Test func theServiceIsOtorongoWhenItsFileIsInstalledElseLogin() throws {
        let dir = NSTemporaryDirectory() + "pam-\(getpid())"
        try FileManager.default.createDirectory(atPath: dir, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(atPath: dir) }
        #expect(PAM.defaultService(environment: [:], directories: [dir]) == "login")
        FileManager.default.createFile(atPath: dir + "/otorongo", contents: Data())
        #expect(PAM.defaultService(environment: [:], directories: [dir]) == "otorongo")
    }

    @Test func theEnvironmentNamesTheServiceButNotAPath() {
        #expect(PAM.defaultService(environment: ["OTO_PAM_SERVICE": "sshd"], directories: []) == "sshd")
        #expect(PAM.defaultService(environment: ["OTO_PAM_SERVICE": "../x"], directories: []) == "login")
    }
}
