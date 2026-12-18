// SPDX-License-Identifier: BSD-2-Clause

import Foundation
import Testing
@testable import GreeterCore

private struct Fake: Authenticator {
    var result: AuthResult
    func authenticate(user: String, password: String) -> AuthResult {
        password == "right" ? .accepted : result
    }
}

@Suite struct GreeterModelTests {
    let jim = GreeterUser(name: "jim", fullName: "Jim Midnite", uid: 1001)
    let ann = GreeterUser(name: "ann", fullName: "Ann Other", uid: 1002)

    @Test func onePersonIsListedFirstWithRestartAndShutDownBesideIt() {
        var m = GreeterModel(users: [jim], computerName: "Jim Midnite's Computer")
        #expect(m.screen == .users(selected: 0) && m.showsPowerButtons)   // login-1
        m.chooseSelected()
        #expect(m.screen == .password(jim) && !m.showsPowerButtons)       // login-2: Go Back and Log In instead
        m.goBack()
        #expect(m.screen == .users(selected: 0))
    }

    @Test func severalPeopleAreListedAndChosenWithTheKeys() {
        var m = GreeterModel(users: [jim, ann], computerName: "x")
        #expect(m.screen == .users(selected: 0))
        m.moveSelection(by: 1); m.moveSelection(by: 5)
        #expect(m.screen == .users(selected: 1))
        m.chooseSelected()
        #expect(m.screen == .password(ann))
        m.goBack()
        #expect(m.screen == .users(selected: 0))
    }

    @Test func aRightPasswordStartsTheSession() {
        var m = GreeterModel(users: [jim], computerName: "x")
        m.chooseSelected()
        #expect(m.logIn(password: "right", using: Fake(result: .rejected)) == .startSession(jim))
        #expect(m.screen == .loggingIn(jim) && !m.showsPowerButtons)
    }

    @Test func aWrongPasswordShakesAndStaysOnThePassword() {
        var m = GreeterModel(users: [jim], computerName: "x")
        m.chooseSelected()
        #expect(m.logIn(password: "wrong", using: Fake(result: .rejected)) == .none)
        #expect(m.screen == .password(jim) && m.shakes == 1 && m.failures == 1 && m.message == "Login incorrect")
    }

    @Test func threeRefusalsSendAChoiceBackToTheList() {
        var m = GreeterModel(users: [jim, ann], computerName: "x")
        m.choose(0)
        for _ in 0 ..< 3 { _ = m.logIn(password: "wrong", using: Fake(result: .rejected)) }
        #expect(m.screen == .users(selected: 0) && m.failures == 0 && m.shakes == 3)
    }

    @Test func anEmptyPasswordIsNotAnAttempt() {
        var m = GreeterModel(users: [jim], computerName: "x")
        m.chooseSelected()
        #expect(m.logIn(password: "", using: Fake(result: .rejected)) == .none)
        #expect(m.failures == 0 && m.shakes == 0)
    }

    @Test func anUnavailableAuthenticatorIsNotAFailure() {
        var m = GreeterModel(users: [jim], computerName: "x")
        m.chooseSelected()
        #expect(m.logIn(password: "x", using: Fake(result: .unavailable("PAM is not available"))) == .none)
        #expect(m.failures == 0 && m.shakes == 0 && m.message == "PAM is not available" && m.screen == .password(jim))
    }

    @Test func powerButtonsAreOnTheFirstScreenOnly() {
        var m = GreeterModel(users: [jim, ann], computerName: "x")
        #expect(m.power(.restart) == .restart && m.power(.shutDown) == .shutDown)
        m.choose(0)
        #expect(m.power(.restart) == .none)
    }

    @Test func theUserListSkipsSystemAccountsAndNoLoginShells() {
        let passwd = Array("""
        root:x:0:0:root:/root:/bin/sh
        daemon:x:1:1:daemon:/:/usr/sbin/nologin
        # a comment
        jim:x:1001:1001:Jim Midnite,,,:/home/jim:/bin/zsh
        ann:x:1002:1002::/home/ann:/bin/sh
        bot:x:1003:1003:Bot:/home/bot:/usr/sbin/nologin
        nobody:x:65534:65534:nobody:/:/bin/false
        bad:x:notanumber:1:x:/:/bin/sh
        """.utf8)
        #expect(UserList.parse(passwd: passwd) == [
            GreeterUser(name: "jim", fullName: "Jim Midnite", uid: 1001),
            GreeterUser(name: "ann", fullName: "ann", uid: 1002),
        ])
    }
}
