// SPDX-License-Identifier: BSD-2-Clause

import Testing
@testable import LockCore

@Suite struct LockModelTests {
    @Test func typingShowsOnlyDotsAndReturnTakesThePassword() {
        var m = LockModel()
        m.type("pa"); m.type("ss")
        #expect(m.dots == 4)
        #expect(m.submit() == "pass")
        #expect(m.dots == 0 && m.state == .checking)       // forgotten as soon as it is sent
    }

    @Test func nothingToCheckIsNotAnAttempt() {
        var m = LockModel()
        #expect(m.submit() == nil && m.state == .waiting)
        m.type("x"); _ = m.submit()
        #expect(m.submit() == nil)                          // already checking
    }

    @Test func aRefusalShowsAMessageAndTypingGoesOn() {
        var m = LockModel()
        m.type("bad"); _ = m.submit()
        m.answered(.rejected)
        #expect(m.state == .refused("Incorrect password") && m.refusals == 1)
        m.type("g")
        #expect(m.state == .waiting && m.dots == 1)
    }

    @Test func anUnavailableCheckerIsNotAPasswordRefusal() {
        var m = LockModel()
        m.type("x"); _ = m.submit()
        m.answered(.unavailable("PAM is not available"))
        #expect(m.state == .refused("PAM is not available") && m.refusals == 0)
    }

    @Test func theRightPasswordUnlocksAndNothingWorksAfter() {
        var m = LockModel()
        m.type("ok"); _ = m.submit()
        m.answered(.accepted)
        #expect(m.state == .unlocked)
        m.type("more"); #expect(m.dots == 0)
    }

    @Test func keysDoNothingWhileChecking() {
        var m = LockModel()
        m.type("a"); _ = m.submit()
        m.type("b"); m.backspace(); m.clear()
        #expect(m.state == .checking && m.dots == 0)
    }

    @Test func controlCharactersAreNotPartOfAPassword() {
        var m = LockModel()
        m.type("a\u{1b}b\r\n\t")
        #expect(m.dots == 2)
        m.backspace(); #expect(m.dots == 1)
        m.clear(); #expect(m.dots == 0)
    }

    @Test func thereIsALongestPassword() {
        var m = LockModel()
        m.type(String(repeating: "a", count: 500))
        #expect(m.dots == LockModel.longest)
    }
}
