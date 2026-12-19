// SPDX-License-Identifier: BSD-2-Clause
//
// A distributed notification between two AppKit programs, through the real
// `notifyd` (PHASE4 S4.3).

import Testing

extension Sessions {
@Suite struct NotificationTests {
    @Test(.enabled(if: Binaries.missing == nil && Binaries.notifyd != nil))
    func oneProgramHearsWhatAnotherPosts() throws {
        let session = try Session(Binaries.windowServer!, Binaries.app!, appEnvironment: ["OTO_IT_NOTES": "1"],
                                  services: [(Binaries.notifyd!, "com.otorongo.notifyd")])
        try #require(session.line("frame ") != nil, "\(session.appLines)")
        try session.launch(Binaries.app!, with: ["OTO_IT_PING": "from another"])
        #expect(session.said("heard from another 7"), "\(session.appLines)")
        // And nothing else: it wasn't the app's own posting.
        #expect(session.appLines.filter { $0.hasPrefix("heard") }.count == 1)
    }
}
}
