// SPDX-License-Identifier: BSD-2-Clause
//
// The system menu's panels, and logging out (PHASE4 S2.5).

import Testing
import Foundation
import Dispatch
@_spi(Otorongo) import OtoIPC
@_spi(Otorongo) import AppKit
@testable import MenuBarCore

private let machine = ComputerInfo(system: "FreeBSD 15.1", memoryMB: 16384, processor: "A Processor")

extension Bar {
@MainActor @Suite struct PanelTests {
    @Test func aboutShowsThisMachineAndComesForwardAgain() throws {
        _ = barWindow()
        let panels = SystemPanels(info: { machine }, logOut: {})
        panels.run(.aboutThisComputer)
        let about = try #require(panels.about)
        #expect(about.isVisible && about.title == "About This Computer")
        let shown = texts(of: about)
        #expect(shown.contains("FreeBSD 15.1") && shown.contains("Memory: 16384 MB") && shown.contains("A Processor"))
        #expect(!shown.contains { $0.contains("Apple") }, "Otorongo's words")
        let mark = try #require(about.contentView?.subviews.first { $0 is AboutMarkView }, "our mark where Jaguar's X is")
        #expect(mark.frame == NSRect(x: 94, y: 14, width: 100, height: 100))
        about.close()
        panels.run(.aboutThisComputer)
        #expect(panels.about === about && about.isVisible)
        about.close()
    }

    @Test func moreInfoIsOnAndAsksForSystemProfiler() throws {
        _ = barWindow()
        var asked = 0
        let panels = SystemPanels(info: { machine }, logOut: {}, moreInfo: { asked += 1 })
        panels.run(.aboutThisComputer)
        let about = try #require(panels.about)
        let more = try #require(about.contentView?.subviews.compactMap { $0 as? NSButton }.first { $0.title == "More Info\u{2026}" })
        #expect(more.isEnabled)
        more.performClick(nil)
        #expect(asked == 1)
        about.close()
    }

    @Test(arguments: [(SystemCommand.logOut, EndingQuestion.logOut), (.restart, .restart), (.shutDown, .shutDown)])
    func whatEndsTheSessionAsksFirstAndReturnAgrees(_ command: SystemCommand, _ question: EndingQuestion) throws {
        _ = barWindow()
        var done: [EndingQuestion] = []
        let panels = SystemPanels(info: { machine }, logOut: { done.append(.logOut) }, restart: { done.append(.restart) },
                                  shutDown: { done.append(.shutDown) })
        panels.run(command)
        let controller = try #require(panels.endingControllers[question])
        #expect(controller.panel.isVisible && done.isEmpty && controller.confirm.title == question.title)
        press(0x1B, in: controller.panel)
        #expect(!controller.panel.isVisible && done.isEmpty, "Escape cancels")
        panels.run(command)
        press(NSCarriageReturnCharacter, in: controller.panel)
        #expect(!controller.panel.isVisible && done == [question])
    }

    @Test func onlyOneQuestionIsAskedAtATime() {
        _ = barWindow()
        let panels = SystemPanels(info: { machine }, logOut: {})
        panels.run(.restart)
        panels.run(.shutDown)
        #expect(panels.endingControllers[.restart]?.panel.isVisible == false && panels.endingControllers[.shutDown]?.panel.isVisible == true)
    }

    @Test func lockScreenAsksAtOnceWithNoPanel() {
        _ = barWindow()
        var locked = 0
        let panels = SystemPanels(info: { machine }, logOut: {}, lockScreen: { locked += 1 })
        panels.run(.lockScreen)
        #expect(locked == 1 && panels.endingControllers.isEmpty && panels.about == nil)
    }

    @Test func systemPreferencesAsksForTheApplicationAtOnceWithNoPanel() {
        _ = barWindow()
        var asked = 0
        let panels = SystemPanels(info: { machine }, logOut: {}, preferences: { asked += 1 })
        panels.run(.systemPreferences)
        #expect(asked == 1 && panels.endingControllers.isEmpty && panels.about == nil)
    }

    @Test func theSystemMenuItemCarriesTheCommandAndTheApplicationIsLsdsToStart() {
        _ = barWindow()
        let item = SystemMenu.make().items.first { $0.title == "System Preferences\u{2026}" }
        #expect(item.map { $0.isEnabled && SystemMenu.command(of: $0) == .systemPreferences } == true)
        #expect(SystemMenu.preferencesIdentifier == "com.otorongo.systempreferences")
    }

    @Test func loggingOutAsksLoginwindowWithoutWaiting() throws {
        let base = ProcessInfo.processInfo.environment["XDG_RUNTIME_DIR"].flatMap { $0.utf8.count < 40 ? $0 : nil } ?? "/tmp"
        let path = "\(base)/oto-lo-\(getpid())-\(UInt32.random(in: 0..<UInt32.max)).sock"
        let server = try IPC.Server(path: path, mode: 0o600)
        defer { unlink(path) }
        try server.setNonBlocking(true)
        let answered = DispatchSemaphore(value: 0)
        nonisolated(unsafe) var why: String? = "unanswered"
        LoginWindow.logOut(at: path) { why = $0; answered.signal() }
        var asked: String?
        let end = Date().addingTimeInterval(0.5)
        while asked == nil, Date() < end {
            _ = try? server.serveOne { request in
                asked = request.string("method")
                var reply = Msg()
                reply.set("ok", true)
                return reply
            }
            usleep(2_000)
        }
        #expect(answered.wait(timeout: .now() + 0.5) == .success)
        #expect(asked == "logout" && why == nil)
    }

    @Test func lockingTheScreenAsksLoginwindowForTheLock() throws {
        let base = ProcessInfo.processInfo.environment["XDG_RUNTIME_DIR"].flatMap { $0.utf8.count < 40 ? $0 : nil } ?? "/tmp"
        let path = "\(base)/oto-lo-\(getpid())-\(UInt32.random(in: 0..<UInt32.max)).sock"
        let server = try IPC.Server(path: path, mode: 0o600)
        defer { unlink(path) }
        try server.setNonBlocking(true)
        let answered = DispatchSemaphore(value: 0)
        nonisolated(unsafe) var why: String? = "unanswered"
        LoginWindow.lock(at: path) { why = $0; answered.signal() }
        var asked: String?
        let end = Date().addingTimeInterval(0.5)
        while asked == nil, Date() < end {
            _ = try? server.serveOne { request in
                asked = request.string("method")
                var reply = Msg()
                reply.set("ok", true)
                return reply
            }
            usleep(2_000)
        }
        #expect(answered.wait(timeout: .now() + 0.5) == .success)
        #expect(asked == "lock" && why == nil)
    }
}
}

@Suite struct ComputerInfoTests {
    @Test func itReadsThisMachine() {
        let info = ComputerInfo.current()
        #expect(info.memoryMB > 100 && info.system.contains(" "))
        // A model's name, not the architecture it falls back to.
        #expect(info.processor.contains(" "), "\(info.processor)")
    }

    @Test func theReleaseAndProcessorAreReadAsBytes() {
        #expect(ComputerInfo.system(name: "FreeBSD", release: "15.1-RELEASE-p2") == "FreeBSD 15.1")
        let cpuinfo = "processor\t: 0\r\nmodel name\t: Some CPU @ 3 GHz\nmodel name\t: another\n"
        #expect(ComputerInfo.processorName(cpuinfo: [UInt8](cpuinfo.utf8)) == "Some CPU @ 3 GHz")
        #expect(ComputerInfo.processorName(cpuinfo: [UInt8]("flags: x\n".utf8)) == nil)
    }
}
