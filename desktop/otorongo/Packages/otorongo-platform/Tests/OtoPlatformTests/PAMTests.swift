// SPDX-License-Identifier: BSD-2-Clause
//
// PAM itself is not run here (a refusal is delayed by design, and a test must not take a second): only the
// answer for a system that has none, and that nothing is left open.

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
}
