// SPDX-License-Identifier: BSD-2-Clause

import Testing
@_spi(Otorongo) import LoginWindowCore

@Suite struct GreeterAnswerTests {
    @Test func readsTheThreeAnswers() {
        #expect(GreeterAnswer.parse(Array("session jim\n".utf8)) == .session("jim"))
        #expect(GreeterAnswer.parse(Array("restart\n".utf8)) == .restart)
        #expect(GreeterAnswer.parse(Array("shutdown".utf8)) == .shutDown)
    }

    @Test func refusesWhatIsNotAnAnswer() {
        for bad in ["", "\n", "session\n", "session \n", "session a/b\n", "session ../x\n", "sessionjim\n", "reboot\n", "session jim smith\n"] {
            #expect(GreeterAnswer.parse(Array(bad.utf8)) == nil, "\(bad)")
        }
        #expect(GreeterAnswer.parse([0x73, 0x65, 0x73, 0x73, 0x69, 0x6f, 0x6e, 0x20, 0xff]) == nil)
    }

    @Test func onlyTheFirstLineCounts() {
        #expect(GreeterAnswer.parse(Array("restart\nsession jim\n".utf8)) == .restart)
    }
}
