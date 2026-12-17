// SPDX-License-Identifier: BSD-2-Clause

@_spi(Otorongo) import AppKit
import Foundation
import OtoIPC
import PrefPaneKit
import Testing
@testable import SystemPreferencesPanes

@MainActor
@Suite struct DateTimePaneTests {
    /// 2004-05-20 16:21:00 in Los Angeles, as `timedate-1` shows.
    static let now = Date(timeIntervalSince1970: 1_085_095_260)
    static let zone = "America/Los_Angeles"

    func store() -> PreferenceStore { PreferenceStore(suiteName: "com.otorongo.test.datetime.\(UUID().uuidString)") }
    func model() -> DateTimeModel { DateTimeModel(store(), now: Self.now, zone: Self.zone) }

    /// A sender that records the plans and answers as told.
    final class Helper {
        var plans: [SettingsPlan] = []
        var answer: HelperStatus = .done
        var unreachable = false
        func send(_ p: SettingsPlan) throws -> (HelperStatus, String) {
            plans.append(p)
            if unreachable { throw PlanError.truncated }
            return (answer, answer == .done ? "ok" : "no")
        }
    }

    func pane(_ h: Helper, unlocked: Bool = true, store s: PreferenceStore? = nil) -> DateTimePane {
        _ = NSApplication.shared
        let p = DateTimePane(store: s ?? store(), sender: { try h.send($0) }, now: { Self.now }, timeZone: Self.zone, startsUnlocked: unlocked)
        p.ensureMainView()
        return p
    }

    // MARK: The model

    @Test func theModelReadsTheClockInItsZone() {
        let m = model()
        #expect((m.year, m.month, m.day) == (2004, 5, 20))
        #expect((m.hour, m.minute, m.second) == (16, 21, 0))
        #expect(m.timeText == "16 : 21 : 00" && m.isPM && !m.clockEdited)
    }

    @Test func calendarArithmeticIsRight() {
        #expect(DateTimeModel.daysIn(month: 2, year: 2004) == 29 && DateTimeModel.daysIn(month: 2, year: 1900) == 28)
        #expect(DateTimeModel.daysIn(month: 2, year: 2000) == 29 && DateTimeModel.daysIn(month: 4, year: 2004) == 30)
        // May 2004 began on a Saturday; the 20th was a Thursday.
        #expect(DateTimeModel.weekday(year: 2004, month: 5, day: 1) == 6)
        #expect(DateTimeModel.weekday(year: 2004, month: 5, day: 20) == 4)
        #expect(CalendarView.cell(forDay: 1, year: 2004, month: 5) == (0, 6))
        #expect(CalendarView.cell(forDay: 31, year: 2004, month: 5) == (5, 1))
    }

    @Test func steppingMonthsCarriesAndKeepsTheDayInRange() {
        var m = model()
        m.setDate(year: 2004, month: 1, day: 31)
        m.stepMonth(1)
        #expect((m.year, m.month, m.day) == (2004, 2, 29))
        m.stepMonth(-2)
        #expect((m.year, m.month) == (2003, 12))
        m.stepYear(1)
        #expect(m.year == 2004)
        #expect(m.clockEdited)
    }

    @Test func aTypedTimeIsParsedOrRefused() {
        #expect(DateTimeModel.parseTime("16 : 21 : 00")! == (16, 21, 0))
        #expect(DateTimeModel.parseTime("7:05")! == (7, 5, 0))
        #expect(DateTimeModel.parseTime("24:00") == nil && DateTimeModel.parseTime("12:60") == nil)
        #expect(DateTimeModel.parseTime("noon") == nil && DateTimeModel.parseTime("1:2:3:4") == nil)
    }

    @Test func theMinuteStepWrapsWithoutTouchingTheHour() {
        var m = model()
        m.setTime(hour: 9, minute: 59, second: 30)
        m.stepMinute(1)
        #expect((m.hour, m.minute, m.second) == (9, 0, 30))
        m.stepMinute(-1)
        #expect(m.minute == 59)
    }

    @Test func plansAreTheZoneThenTheClockAndOnlyWhatChanged() {
        var m = model()
        #expect(m.plans().isEmpty)
        m.setTime(hour: 17, minute: 0, second: 0)
        // 39 minutes after the 16:21:00 of `now`.
        let seventeen: Int64 = 1_085_095_260 + 2_340
        #expect(m.plans() == [SettingsPlan.setTime(epochSeconds: seventeen)])
        m.setZone("America/New_York")
        // The clock is read in the new zone: 17:00 in New York is 14:00 in Los Angeles.
        let inNewYork: Int64 = seventeen - 10_800
        let want: [SettingsPlan] = [.setTimeZone("America/New_York"), .setTime(epochSeconds: inNewYork)]
        #expect(m.plans() == want)
        m.zoneApplied(); m.clockApplied()
        #expect(m.plans().isEmpty)
    }

    @Test func everyCityIsAZoneTheHelperTakes() {
        for c in DateTimeModel.cities { #expect(PlanWire.isValidTimeZone(c.zone), "\(c.name)") }
        #expect(DateTimeModel.cities[0].name.hasPrefix("Cupertino"))
    }

    @Test func theUsersChoicesRoundTrip() {
        let s = store()
        var m = DateTimeModel(s, now: Self.now, zone: Self.zone)
        m.useNetworkTime = true; m.server = 2; m.showClock = false; m.analog = true; m.showSeconds = true
        m.showAMPM = false; m.showWeekday = false; m.flashSeparators = true; m.hour24 = true
        m.write(to: s)
        let back = DateTimeModel(s, now: Self.now, zone: Self.zone)
        #expect(back.useNetworkTime)
        #expect(back.server == 2)
        #expect(!back.showClock)
        #expect(back.analog && back.showSeconds)
        #expect(!back.showAMPM && !back.showWeekday)
        #expect(back.flashSeparators && back.hour24)
    }

    // MARK: The pane

    @Test func theClockAndCalendarShowTheNow() throws {
        let p = pane(Helper())
        #expect(p.timeField?.stringValue == "16 : 21 : 00")
        #expect(p.monthLabel?.stringValue == "May" && p.yearLabel?.stringValue == "2004")
        #expect(p.pmLabel?.stringValue == "PM")
        #expect(p.calendarView?.day == 20)
        let a = ClockView.angles(hour: 16, minute: 21, second: 0)
        let wantHour: Double = (4 + 21.0 / 60) / 12 * 2 * Double.pi
        let wantMinute: Double = 21.0 / 60 * 2 * Double.pi
        #expect(abs(a.hour - wantHour) < 1e-9)
        #expect(abs(a.minute - wantMinute) < 1e-9)
        #expect(a.second == 0)
    }

    @Test func lockedNothingIsSent() {
        let h = Helper()
        let p = pane(h, unlocked: false)
        #expect(p.needsPadlock)
        #expect(p.timeField?.isEnabled == false)
        #expect(p.cityPopUp?.isEnabled == false)
        p.timeField?.stringValue = "17 : 00 : 00"
        NSApp.sendAction(Selector("timeTyped:"), to: p, from: p.timeField)
        #expect(p.model.hour == 16)           // the control was off: nothing was taken
        NSApp.sendAction(Selector("save:"), to: p, from: nil)
        #expect(h.plans.isEmpty && p.status.contains("lock"))
        p.arrowPressed("monthForward")
        #expect(p.model.month == 5)
    }

    @Test func unlockingTurnsTheControlsOn() {
        let p = pane(Helper(), unlocked: false)
        p.isUnlocked = true
        #expect(p.timeField?.isEnabled == true)
        #expect(p.cityPopUp?.isEnabled == true)
        #expect(p.stepper?.isEnabled == true)
    }

    @Test func savingSendsTheEditedClockThroughTheHelper() {
        let h = Helper()
        let p = pane(h)
        p.timeField?.stringValue = "17 : 00 : 00"
        NSApp.sendAction(Selector("timeTyped:"), to: p, from: p.timeField)
        p.dayPicked(21)
        NSApp.sendAction(Selector("save:"), to: p, from: nil)
        let nextDay: Int64 = 1_085_095_260 + 2_340 + 86_400
        let want: [SettingsPlan] = [.setTime(epochSeconds: nextDay)]
        #expect(h.plans == want)
        #expect(!p.model.clockEdited)
        NSApp.sendAction(Selector("save:"), to: p, from: nil)
        #expect(h.plans.count == 1)           // nothing more was changed
    }

    @Test func aRefusalKeepsTheEditAndSaysSo() {
        let h = Helper()
        h.answer = .notPermitted
        let p = pane(h)
        p.dayPicked(1)
        NSApp.sendAction(Selector("save:"), to: p, from: nil)
        #expect(p.model.clockEdited && p.status.contains("administrator"))
        h.unreachable = true
        NSApp.sendAction(Selector("save:"), to: p, from: nil)
        #expect(p.status.contains("could not be reached"))
    }

    @Test func revertGoesBackToTheSystemsClock() {
        let h = Helper()
        let p = pane(h)
        p.arrowPressed("yearForward")
        #expect(p.yearLabel?.stringValue == "2005")
        NSApp.sendAction(Selector("revert:"), to: p, from: nil)
        #expect(p.yearLabel?.stringValue == "2004" && h.plans.isEmpty)
    }

    @Test func choosingACitySendsTheZoneAtOnce() throws {
        let h = Helper()
        let p = pane(h)
        let pop = try #require(p.cityPopUp)
        let i = DateTimeModel.cities.firstIndex { $0.zone == "Europe/Paris" }!
        pop.selectItem(at: i)
        NSApp.sendAction(Selector("cityChosen:"), to: p, from: pop)
        #expect(h.plans == [.setTimeZone("Europe/Paris")])
        #expect(p.model.zone == "Europe/Paris" && !p.model.zoneChanged)
        // The system's clock is read again in the new zone: 16:21 in Los Angeles is 01:21 the next day in Paris.
        #expect(p.model.hour == 1 && p.model.day == 21)
    }

    @Test func aCityTheHelperRefusesLeavesTheMenuOnTheZoneInUse() throws {
        let h = Helper()
        h.answer = .failed
        let p = pane(h)
        let pop = try #require(p.cityPopUp)
        pop.selectItem(at: DateTimeModel.cities.firstIndex { $0.zone == "Asia/Tokyo" }!)
        NSApp.sendAction(Selector("cityChosen:"), to: p, from: pop)
        #expect(p.status.hasPrefix("The change failed"))
    }

    @Test func networkTimeAndTheMenuBarClockAreKept() throws {
        let s = store()
        let p = pane(Helper(), store: s)
        let box = try #require(p.networkBox)
        box.state = .on
        NSApp.sendAction(Selector("networkChanged:"), to: p, from: box)
        let server = try #require(p.serverPopUp)
        server.selectItem(at: 1)
        NSApp.sendAction(Selector("serverChosen:"), to: p, from: server)
        let sec = try #require(p.clockControls["seconds"] as? NSButton)
        sec.state = .on
        NSApp.sendAction(Selector("clockOptionChanged:"), to: p, from: sec)
        let view = try #require(p.clockControls["viewAs"] as? NSPopUpButton)
        view.selectItem(at: 1)
        NSApp.sendAction(Selector("clockOptionChanged:"), to: p, from: view)
        let back = DateTimeModel(s, now: Self.now, zone: Self.zone)
        #expect(back.useNetworkTime)
        #expect(back.server == 1)
        #expect(back.showSeconds && back.analog)
        NSApp.sendAction(Selector("setTimeNow:"), to: p, from: nil)
        #expect(p.status.contains("not available"))
    }

    @Test func theOpenInternationalButtonAsksForThatPane() {
        let p = pane(Helper())
        var asked: [String] = []
        p.openPane = { asked.append($0) }
        NSApp.sendAction(Selector("openInternational:"), to: p, from: nil)
        #expect(asked == ["international"])
    }
}
