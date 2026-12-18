// SPDX-License-Identifier: BSD-2-Clause

import Foundation
import Testing
@testable import MenuBarCore

private func plist(_ body: String) -> Data {
    Data("<?xml version=\"1.0\" encoding=\"UTF-8\"?><plist version=\"1.0\"><dict>\(body)</dict></plist>".utf8)
}

@Suite struct IdleLockSettingsTests {
    @Test func theTimeCountsOnlyWhenAPasswordIsAsked() {
        let time = "<key>idleTime</key><integer>1200</integer>"
        #expect(IdleLockSettings(plist: plist(time + "<key>askForPassword</key><integer>1</integer>")).seconds == 1200)
        #expect(IdleLockSettings(plist: plist(time + "<key>askForPassword</key><integer>0</integer>")).seconds == nil)
        #expect(IdleLockSettings(plist: plist(time)).seconds == nil)
    }

    @Test func neverAndNonsenseMeanNever() {
        let ask = "<key>askForPassword</key><integer>1</integer>"
        for time in ["<integer>0</integer>", "<integer>-5</integer>", "<integer>86401</integer>", "<string>60</string>", "<real>60.5</real>"] {
            #expect(IdleLockSettings(plist: plist(ask + "<key>idleTime</key>" + time)).seconds == nil, "\(time)")
        }
        #expect(IdleLockSettings(plist: plist(ask + "<key>idleTime</key><integer>86400</integer>")).seconds == 86_400)
        #expect(IdleLockSettings(plist: nil).seconds == nil)
        #expect(IdleLockSettings(plist: Data("not a plist".utf8)).seconds == nil)
        #expect(IdleLockSettings(plist: Data()).seconds == nil)
    }

    @Test func theFileIsInTheDomainWhereUserDefaultsKeepsIt() {
        #expect(IdleLockSettings.path(home: "/home/u", environment: [:]) == "/home/u/.config/org.otorongo.screensaver.plist")
        #expect(IdleLockSettings.path(home: "/home/u", environment: ["XDG_CONFIG_HOME": "/etc/x"]) == "/etc/x/org.otorongo.screensaver.plist")
        #expect(IdleLockSettings.path(home: "/home/u", environment: ["XDG_CONFIG_HOME": "rel"]) == "/home/u/.config/org.otorongo.screensaver.plist")
    }
}

@MainActor @Suite struct IdleLockTests {
    final class Token {}

    @Test func itArmsOnceForATimeRearmsOnAChangeAndLetsGoOnNever() {
        var settings = IdleLockSettings(seconds: 300)
        var armed: [UInt32] = []
        let idle = IdleLock(read: { settings }, arm: { s, _ in armed.append(s); return Token() }, lock: {})
        idle.reload(); idle.reload()
        #expect(armed == [300] && idle.armedSeconds == 300)
        settings.seconds = 600
        idle.reload()
        #expect(armed == [300, 600])
        settings.seconds = nil
        idle.reload()
        #expect(armed == [300, 600] && idle.armedSeconds == nil)
    }

    @Test func noWatchIsMadeForNever() {
        var locks = 0
        let idle = IdleLock(read: { IdleLockSettings() }, arm: { _, _ in Issue.record("armed for never"); return nil },
                            lock: { locks += 1 })
        idle.reload()
        #expect(idle.armedSeconds == nil && locks == 0)
    }
}
