// SPDX-License-Identifier: BSD-2-Clause
//
// The Installer's window and model (docs/system/installer.md §4.6), without a
// display: the steps in order, what each waits for, the plan it sends (the
// password only as its hash), and the window driven through an install
// against a recorded service.

@_spi(Otorongo) import AppKit
import Foundation
import InstallKit
import Testing
@testable import InstallerCore

/// What the installer case's plan hashes to (`openssl passwd -6 -salt abyssinstallsalt install-test`).
private let caseHash = "$6$abyssinstallsalt$rvoMbdixgmHLacETGf6ZEJpgqLNCpqqVBt7elT4xxuXS2Z3ucM0ZOMxTNEciifDvExwNaES3hQK9Kat92hLmj/"

private func filled() -> InstallerModel {
    var m = InstallerModel()
    m.received(.sample)
    m.agreed = true
    m.disk = 1
    m.fullName = "Kim Doe"
    m.password = "install-test"
    m.verify = "install-test"
    return m
}

@Suite struct ModelTests {
    @Test func theStepsAreJaguarsWithTheAccountBeforeTheCopy() {
        #expect(Pane.allCases.map(\.label) == ["Introduction", "Read Me", "License", "Select Destination",
                                               "Installation Type", "Your Account", "Installing", "Finish Up"])
    }

    @Test func theShortNameFollowsTheFullName() {
        #expect(InstallerModel.suggestedLogin("Kim Doe") == "kimdoe")
        #expect(InstallerModel.suggestedLogin("2 José O'Neil") == "josoneil", "letters and digits, not first")
        #expect(InstallerModel.suggestedLogin(String(repeating: "a", count: 40)).utf8.count == 16)
        var m = filled()
        #expect(m.login == "kimdoe")
        m.shortName = "kim"
        #expect(m.login == "kim")
    }

    @Test func eachStepSaysWhatItWaitsFor() {
        var m = InstallerModel()
        #expect(m.needs(.license) != nil && m.needs(.destination) != nil)
        m.received(.sample)
        m.disk = 0
        #expect(m.needs(.destination) == MachineFacts.sample.disks[0].unavailable, "the medium is never offered")
        m = filled()
        for p in Pane.allCases where p.rawValue < Pane.installing.rawValue { #expect(m.needs(p) == nil, "\(p)") }
        m.verify = "other"
        #expect(m.needs(.account)?.contains("not the same") == true)
        m.verify = m.password
        m.hostname = "-bad-"
        #expect(m.needs(.account)?.contains("computer name") == true)
    }

    @Test func theDiskIsNamedWithWhatWillBeErased() {
        var m = filled()
        #expect(m.erasureNotice?.contains("empty") == true)
        m.disk = 2
        let notice = m.erasureNotice ?? ""
        #expect(notice.contains("erased") && notice.contains("\"rootfs\"") && notice.contains("223.6 GB"))
    }

    @Test func theClockIsLocalTimeUnlessSaidToBeUTC() throws {
        var m = filled()
        #expect(try #require(m.plan(salt: "abyssinstallsalt")).hardwareClock == .local)
        m.clockIsUTC = true
        #expect(try #require(m.plan(salt: "abyssinstallsalt")).hardwareClock == .utc)
    }

    @Test func anExportedPoolIsNamedWithItsPartition() {
        var m = filled()
        var facts = MachineFacts.sample
        facts.disks[2].contents[1] = ErasedPartition(index: 2, type: "freebsd-zfs", label: "zfs0", pool: "tank")
        m.received(facts)
        m.disk = 2
        #expect(m.erasureNotice?.contains("partition 2, freebsd-zfs \"zfs0\" (ZFS pool tank)") == true)
    }

    @Test func thePlanCarriesTheHashNeverThePassword() throws {
        let m = filled()
        let plan = try #require(m.plan(salt: "abyssinstallsalt"))
        #expect(plan.account.passwordHash == caseHash, "crypt(3) SHA-512, as openssl makes it")
        #expect(plan.account.login == "kimdoe" && plan.disk.serial == "abyssown" && plan.erase.isEmpty)
        let list = String(decoding: try plan.propertyList(), as: UTF8.self)
        #expect(!list.contains("install-test"))
        #expect(InstallerModel.randomSalt() != InstallerModel.randomSalt())
        var unready = m
        unready.agreed = false
        #expect(unready.plan() == nil)
    }

    @Test func onlyAnEncryptedDiskCarriesThePasswordAsItsPassphrase() throws {
        var m = filled()
        #expect(try #require(m.plan(salt: "abyssinstallsalt")).diskPassphrase == nil)
        m.layout = .encryptedZfs
        let plan = try #require(m.plan(salt: "abyssinstallsalt"))
        #expect(plan.diskPassphrase == "install-test" && plan.account.passwordHash == caseHash)
    }

    @Test func sizesAreShownAsJaguarDid() {
        #expect(InstallerModel.size(16 << 30) == "16 GB")
        #expect(InstallerModel.size(240_057_409_536) == "223.6 GB")
        #expect(InstallerModel.size(512 << 20) == "512 MB")
    }
}

@MainActor
@Suite struct WindowTests {
    private func window(_ service: RecordedService = RecordedService(facts: .sample)) -> InstallerWindowController {
        NSApplication.shared._backend = OffscreenBackendProvider()
        return InstallerWindowController(service: service, inBackground: false, readMe: "read me", license: "license")
    }

    @Test func theWindowGoesThroughAnInstallToRestart() {
        let c = window()
        #expect(c.model.facts == .sample, "the machine was asked for at once")
        #expect(c.model.pane == .introduction && !c.back.isEnabled)
        c.goOn(nil); c.goOn(nil)
        #expect(c.model.pane == .license)
        c.fill { $0.agreed = true }
        c.goOn(nil)
        #expect(c.model.pane == .destination && !c.next.isEnabled, "nothing chosen yet")
        c.choose(disk: 1)
        #expect(c.next.isEnabled)
        c.goOn(nil); c.goOn(nil)
        #expect(c.model.pane == .account)
        c.fill { m in m.fullName = "Kim Doe"; m.password = "pw"; m.verify = "pw" }
        c.goOn(nil)
        #expect(c.model.pane == .finishUp && c.model.progress == .done(device: "nda0"))
        #expect(c.next.title == "Restart" && c.back.isHidden)
    }

    @Test func aRefusalStaysOnTheAccountStep() {
        let c = window(RecordedService(facts: .sample, refusal: "nda0 is in use."))
        c.fill { m in m.agreed = true; m.disk = 1; m.fullName = "Kim Doe"; m.password = "pw"; m.verify = "pw"
            m.pane = .account }
        c.goOn(nil)
        #expect(c.model.pane == .account && c.model.refusal == "nda0 is in use.")
    }

    @Test func aFailedInstallSaysWhyAndOffersQuit() {
        let c = window()
        c.received(.failed(index: 6, purpose: "copy the system", output: "dd: Input/output error"))
        #expect(c.model.pane == .finishUp && c.next.title == "Quit")
        guard case .stopped(let why) = c.model.progress else { Issue.record("not stopped"); return }
        #expect(why.contains("could not copy the system") && why.contains("Input/output error"))
    }

    @Test func goBackIsNotOfferedOnceTheCopyStarts() {
        let c = window()
        c.fill { $0.pane = .installing }
        #expect(!c.model.canGoBack && !c.next.isEnabled)
    }
}

@MainActor @Suite struct DriverTests {
    private func drive(_ service: RecordedService, _ script: DriveScript) -> (InstallerDriver, [String]) {
        NSApplication.shared._backend = OffscreenBackendProvider()
        let c = InstallerWindowController(service: service, inBackground: false, readMe: "read me", license: "license")
        let said = Box()
        let d = InstallerDriver(controller: c, script: script) { said.lines.append($0) }
        for _ in 0..<40 where !d.step() {}
        return (d, said.lines)
    }

    private final class Box: @unchecked Sendable { var lines: [String] = [] }

    private let kim = DriveScript(disk: "nda0", fullName: "Kim Doe", password: "pw", swapMiB: 512)

    @Test func aScriptIsDrivenThroughEveryStepToTheEnd() {
        let (d, said) = drive(RecordedService(facts: .sample), kim)
        #expect(d.outcome == .done(device: "nda0"))
        #expect(said.first == "Introduction" && said.contains("Your Account") && said.last == "done: nda0")
        #expect(d.controller.model.swapMiB == 512 && d.controller.model.login == "kimdoe")
    }

    @Test func theLayoutIsTheScriptsAndOnlyWhatIsOffered() {
        var s = kim
        s.layout = .zfs
        let (d, _) = drive(RecordedService(facts: .sample), s)
        #expect(d.outcome == .done(device: "nda0") && d.controller.model.layout == .zfs)
        var facts = MachineFacts.sample
        facts.layouts = [.ufs]
        #expect(drive(RecordedService(facts: facts), s).0.outcome == .stopped("the zfs layout is not offered"))
    }

    @Test func aRefusalEndsTheDrive() {
        let (d, said) = drive(RecordedService(facts: .sample, refusal: "nda0 is in use."), kim)
        #expect(d.outcome == .stopped("nda0 is in use.") && said.last == "stopped: nda0 is in use.")
    }

    @Test func aDiskTheMachineDoesNotOfferEndsTheDrive() {
        var s = kim
        s.disk = "nvd9"
        #expect(drive(RecordedService(facts: .sample), s).0.outcome == .stopped("no disk nvd9 is offered"))
        s.disk = "da0"
        guard case .stopped(let why) = drive(RecordedService(facts: .sample), s).0.outcome else {
            Issue.record("the medium was chosen"); return
        }
        #expect(why.hasPrefix("da0: "))
    }

    @Test func theScriptIsReadFromAPropertyList() {
        let plist = """
            <?xml version="1.0" encoding="UTF-8"?>
            <plist version="1.0"><dict><key>disk</key><string>nda0</string><key>fullName</key><string>Kim Doe</string>
            <key>password</key><string>pw</string><key>swapMiB</key><integer>512</integer></dict></plist>
            """
        #expect(DriveScript(propertyList: Array(plist.utf8)) == kim)
        let utc = plist.replacingOccurrences(of: "</dict>", with: "<key>clockIsUTC</key><true/></dict>")
        #expect(DriveScript(propertyList: Array(utc.utf8))?.clockIsUTC == true)
        #expect(DriveScript(propertyList: Array("<plist><dict/></plist>".utf8)) == nil)
        #expect(DriveScript(propertyList: [0xff, 0x00]) == nil)
    }
}
