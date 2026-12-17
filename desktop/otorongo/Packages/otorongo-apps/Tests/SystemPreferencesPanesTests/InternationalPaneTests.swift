// SPDX-License-Identifier: BSD-2-Clause

@_spi(Otorongo) import AppKit
import Foundation
import PrefPaneKit
import Testing
@testable import SystemPreferencesPanes

@MainActor
@Suite struct InternationalPaneTests {
    func store() -> PreferenceStore { PreferenceStore(suiteName: "com.otorongo.test.intl.\(UUID().uuidString)") }

    // MARK: Formats

    @Test func theUSSamplesAreTheReferences() {
        let m = InternationalModel()
        #expect(m.date.long() == "Friday, January 2, 2004")
        #expect(m.date.long(abbreviated: true) == "Fri, Jan 2, 2004")
        #expect(m.date.short() == "1/2/04")
        #expect(m.time.format(hour: 0, minute: 34) == "12:34 AM" && m.time.format(hour: 16, minute: 56) == "4:56 PM")
        #expect(m.numbers.money(1234.56) == "$1,234.56")
    }

    @Test func formatsFollowTheChoices() {
        var m = InternationalModel()
        m.date.shortOrder = .yearMonthDay
        m.date.shortCentury = true
        m.date.shortLeadingZeroMonth = true; m.date.shortLeadingZeroDay = true
        m.date.shortSeparator = "-"
        #expect(m.date.short() == "2004-01-02")
        m.date.prefix = "On "
        m.date.longLeadingZeroDay = true
        m.date.elements[0] = .none
        #expect(m.date.long() == "On January 02, 2004")
        m.time.hour24 = true; m.time.leadingZeroHour = true; m.time.separator = "."
        #expect(m.time.format(hour: 4, minute: 56) == "04.56")
        m.time.hour24 = false; m.time.noonAsTwelve = false; m.time.leadingZeroHour = false; m.time.separator = ":"
        #expect(m.time.format(hour: 0, minute: 34) == "0:34 AM" && m.time.format(hour: 12, minute: 5) == "0:05 PM")
        m.time.beforeNoon = "am"
        #expect(m.time.format(hour: 9, minute: 0) == "9:00 am")
    }

    @Test func aRegionLoadsItsFormats() {
        var m = InternationalModel()
        m.setRegion("de_DE")
        #expect(m.date.short() == "02.01.04" && m.time.hour24 && m.numbers.metric)
        #expect(m.numbers.money(1234.56) == "1.234,56 \u{20AC}")
        #expect(m.date.long() == "Friday, 2. January 2004")     // English names only; the order is Germany's
        m.setRegion("en_GB")
        #expect(m.date.long() == "Friday, 2 January 2004" && m.date.short() == "02/01/04")
        m.setRegion("nowhere")
        #expect(m.region == "en_GB")
    }

    @Test func moneyHandlesSmallAndLargeAmounts() {
        let n = NumberFormat()
        #expect(n.money(0.5) == "$0.50" && n.money(999.99) == "$999.99" && n.money(1_234_567.8) == "$1,234,567.80")
        #expect(n.money(-12.3) == "$-12.30")
    }

    @Test func formatStringsAreJaguarsStrftimeStyle() {
        let m = InternationalModel()
        #expect(m.date.longFormatString == "%A, %B %e, %Y")
        #expect(m.date.shortFormatString == "%1m/%1d/%y")
        #expect(m.time.formatString == "%l:%M %p")
        var t = m.time; t.hour24 = true
        #expect(t.formatString == "%k:%M")
    }

    // MARK: Languages

    @Test func movingALanguageReorders() {
        var m = InternationalModel()
        let first = m.languages
        m.moveLanguage(from: 2, to: 0)                // Fran\u{00E7}ais to the top
        #expect(m.languages[0] == "fr" && m.primaryLanguage == "fr")
        #expect(m.languages[1] == first[0])
        m.moveLanguage(from: 0, to: m.languages.count)    // and to the very end
        #expect(m.languages.last == "fr" && m.languages.count == first.count)
        m.moveLanguage(from: 3, to: 4)                // dropped just below itself: no move
        m.moveLanguage(from: 99, to: 0)
        #expect(m.languages.count == first.count && Set(m.languages) == Set(first))
    }

    @Test func theOrderIsKeptUnderJaguarsKey() {
        let s = store()
        var m = InternationalModel()
        m.moveLanguage(from: 5, to: 0)                // Japanese first
        m.write(to: s)
        #expect(s.defaults.stringArray(forKey: "AppleLanguages")?.first == "ja")
        #expect(InternationalModel(s).languages == m.languages)
    }

    @Test func aStoredListWithUnknownOrMissingLanguagesIsMended() {
        let s = store()
        s.defaults.set(["xx", "de", "en"], forKey: InternationalKeys.languages)
        let m = InternationalModel(s)
        #expect(Array(m.languages.prefix(2)) == ["de", "en"])
        #expect(m.languages.count == Language.all.count && !m.languages.contains("xx"))
    }

    // MARK: The store

    @Test func theRegionAndFormatsRoundTrip() {
        let s = store()
        var m = InternationalModel()
        m.setRegion("fr_FR")
        m.date.shortSeparator = "-"
        m.time.beforeNoon = "matin"
        m.numbers.currency = "F"
        m.script = 3
        m.setInput("German", enabled: true)
        m.write(to: s)
        #expect(s.string("AppleLocale", default: "") == "fr_FR")
        #expect(s.bool("AppleMetricUnits", default: false) && s.string("AppleMeasurementUnits", default: "") == "Centimeters")
        #expect(s.string("NSCurrencySymbol", default: "") == "F" && s.string("NSDecimalSeparator", default: "") == ",")
        #expect(InternationalModel(s) == m)
    }

    @Test func aStoredRegionThatIsUnknownFallsBack() {
        let s = store()
        s.set("xx_YY", for: InternationalKeys.locale)
        #expect(InternationalModel(s).region == "en_US")
    }

    // MARK: Input menu

    @Test func atLeastOneLayoutStaysOnAndTheMenuNeedsTwo() {
        var m = InternationalModel()
        #expect(m.enabledInputs == ["U.S."] && !m.showsInputMenu)
        m.setInput("U.S.", enabled: false)
        #expect(m.isEnabled("U.S."))
        m.setInput("French", enabled: true)
        #expect(m.showsInputMenu)
        m.setInput("U.S.", enabled: false)
        #expect(m.enabledInputs == ["French"])
        m.setInput("Klingon", enabled: true)
        #expect(m.enabledInputs == ["French"])
    }

    // MARK: The pane

    @Test func theRegionPopUpsAgreeAndSave() throws {
        _ = NSApplication.shared
        let s = store()
        let pane = InternationalPane(store: s)
        pane.ensureMainView()
        let pop = try #require(pane.regionPopUps.first)
        pop.selectItem(at: Region.all.firstIndex { $0.id == "de_DE" }!)
        NSApp.sendAction(Selector("regionChanged:"), to: pane, from: pop)
        #expect(InternationalModel(s).region == "de_DE")
        // Every tab's region pop-up shows it.
        #expect(pane.regionPopUps.count == 3)
        #expect(pane.regionPopUps.allSatisfy { $0.titleOfSelectedItem == "Germany" })
        #expect((pane.controls["decimal"] as? NSPopUpButton)?.indexOfSelectedItem == 1)
    }

    @Test func theFormatControlsChangeTheModelAndTheSamples() throws {
        _ = NSApplication.shared
        let s = store()
        let pane = InternationalPane(store: s)
        pane.ensureMainView()
        let h24 = try #require(pane.controls["hour24"] as? NSButton)
        NSApp.sendAction(Selector("choiceChanged:"), to: pane, from: h24)
        #expect(InternationalModel(s).time.hour24)
        #expect((pane.controls["noon0"] as? NSButton)?.isEnabled == false)
        let sep = try #require(pane.controls["shortSeparator"] as? NSTextField)
        sep.stringValue = "."
        NSApp.sendAction(Selector("choiceChanged:"), to: pane, from: sep)
        #expect(InternationalModel(s).date.shortSeparator == ".")
        let element = try #require(pane.controls["dateElement1"] as? NSPopUpButton)
        element.selectItem(at: DateElement.none.rawValue)
        NSApp.sendAction(Selector("choiceChanged:"), to: pane, from: element)
        #expect(InternationalModel(s).date.elements[1] == .none)
        let metric = try #require(pane.controls["metric"] as? NSButton)
        NSApp.sendAction(Selector("choiceChanged:"), to: pane, from: metric)
        #expect(InternationalModel(s).numbers.metric)
        #expect((pane.controls["standard"] as? NSButton)?.state == .off)
    }

    @Test func theLanguageListShowsTheOrderAndAcceptsAMove() throws {
        _ = NSApplication.shared
        let s = store()
        let pane = InternationalPane(store: s)
        pane.ensureMainView()
        let t = try #require(pane.languageTable)
        #expect(pane.numberOfRows(in: t) == Language.all.count)
        #expect(pane.tableView(t, objectValueFor: nil, row: 0) as? String == "English")
        var m = pane.model
        m.moveLanguage(from: 1, to: 0)
        #expect(Language.name(m.languages[0]) == "Deutsch")
    }

    @Test func theInputMenuListTogglesLayouts() throws {
        _ = NSApplication.shared
        let s = store()
        let pane = InternationalPane(store: s)
        pane.ensureMainView()
        let t = try #require(pane.inputTable)
        let col = NSTableColumn(identifier: NSUserInterfaceItemIdentifier("on"))
        let box = try #require((pane.tableView(t, viewFor: col, row: 2) as? InputCheckCell)?.box)
        #expect(box.state == .off)
        box.state = .on
        NSApp.sendAction(Selector("inputToggled:"), to: pane, from: box)
        #expect(InternationalModel(s).isEnabled("Czech"))
        let us = try #require((pane.tableView(t, viewFor: col, row: 0) as? InputCheckCell)?.box)
        #expect(us.state == .on)
        #expect(us.isEnabled)   // Czech is on too, so U.S. may be turned off
        let fresh = InternationalPane(store: store())
        fresh.ensureMainView()
        let freshTable = try #require(fresh.inputTable)
        let only = try #require((fresh.tableView(freshTable, viewFor: col, row: 0) as? InputCheckCell)?.box)
        #expect(only.state == .on && !only.isEnabled)   // the only one on stays on
    }

    @Test func theScriptListChoosesTheScript() throws {
        _ = NSApplication.shared
        let s = store()
        let pane = InternationalPane(store: s)
        pane.ensureMainView()
        let t = try #require(pane.scriptTable)
        #expect(t.selectedRow == 1)
        t.selectRowIndexes(IndexSet(integer: 3), byExtendingSelection: false)
        pane.tableViewSelectionDidChange(Notification(name: NSTableView.selectionDidChangeNotification, object: t))
        #expect(InternationalModel(s).script == 3)
    }
}
