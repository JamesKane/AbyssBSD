// SPDX-License-Identifier: BSD-2-Clause
//
// A service's check-in with `bootstrapd`, which must never wait for ever on
// one that has stopped answering.

import Foundation
import Testing
@_spi(Otorongo) @testable import OtoIPC
@_spi(Otorongo) import OtoPlatform

@Suite struct CheckInTimeoutTests {
    @Test func aBootstrapdThatNeverAnswersFailsTheCheckInInsteadOfHangingIt() throws {
        let (mine, theirs) = try IPC.socketPair()
        defer { close(theirs) }
        let began = Date()
        #expect(throws: IPCError.self) {
            _ = try Bootstrap.Registration(name: "com.example.service", bootstrap: OwnedFD(mine), timeout: 0.2)
        }
        #expect(Date().timeIntervalSince(began) < 1.0)
    }
}
