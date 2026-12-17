// SPDX-License-Identifier: BSD-2-Clause
//
// CDs & DVDs, ColorSync, Internet, QuickTime and Speech.

@_spi(Otorongo) import AppKit
import Foundation
import PrefPaneKit
import Testing
@testable import SystemPreferencesPanes

@MainActor
@Suite struct HardwareInternetPanesTests {
    func store() -> PreferenceStore { PreferenceStore(suiteName: "com.otorongo.test.five.\(UUID().uuidString)") }

    @Test func theFiveAreRegisteredAsBuiltPanes() {
        _ = NSApplication.shared
        let r = StandardPanes.registry(store: store())
        for id in ["cdsDvds", "colorSync", "internet", "quickTime", "speech"] {
            #expect(r.pane(id)?.make() is PlaceholderPane == false, "\(id)")
        }
    }

    @Test func discChoicesAreKeptAndClamped() throws {
        _ = NSApplication.shared
        let s = store()
        s.set(99, for: CDsDVDsKeys.video)
        #expect(CDsDVDsModel(s).choice(CDsDVDsKeys.video) == CDsDVDsModel.actions.count - 1)
        let pane = CDsDVDsPane(store: s)
        pane.ensureMainView()
        let p = try #require(pane.popups[CDsDVDsKeys.music])
        p.selectItem(at: 2)
        NSApp.sendAction(Selector("choiceChanged:"), to: pane, from: p)
        #expect(CDsDVDsModel(s).choice(CDsDVDsKeys.music) == 2)
        #expect(pane.popups.count == 3)
    }

    @Test func colorSyncKeepsTheProfile() throws {
        _ = NSApplication.shared
        let s = store()
        let pane = ColorSyncPane(store: s)
        pane.ensureMainView()
        #expect(pane.tabs?.tabViewItems.map(\.label) == ColorSyncModel.tabs)
        let p = try #require(pane.rgbPopup)
        p.selectItem(at: 1)
        NSApp.sendAction(Selector("profileChanged:"), to: pane, from: p)
        #expect(ColorSyncModel(s).rgb == 1)
        s.set(-4, for: ColorSyncKeys.rgb)
        #expect(ColorSyncModel(s).rgb == 0)
    }

    @Test func internetKeepsTheEmailAndHomePage() throws {
        _ = NSApplication.shared
        let s = store()
        let pane = InternetPane(store: s)
        pane.ensureMainView()
        #expect(pane.tabs?.tabViewItems.map(\.label) == InternetModel.tabs)
        let e = try #require(pane.emailField)
        e.stringValue = "a@example.org"
        NSApp.sendAction(Selector("emailChanged:"), to: pane, from: e)
        let h = try #require(pane.homeField)
        h.stringValue = "http://example.org/"
        NSApp.sendAction(Selector("homeChanged:"), to: pane, from: h)
        let m = InternetModel(s)
        #expect(m.email == "a@example.org" && m.homePage == "http://example.org/")
    }

    @Test func quickTimeKeepsSpeedAndAutoplay() throws {
        _ = NSApplication.shared
        let s = store()
        #expect(QuickTimeModel(s) == QuickTimeModel())
        let pane = QuickTimePane(store: s)
        pane.ensureMainView()
        let p = try #require(pane.speedPopup)
        p.selectItem(at: 0)
        NSApp.sendAction(Selector("speedChanged:"), to: pane, from: p)
        let b = try #require(pane.autoplayBox)
        b.state = .off
        NSApp.sendAction(Selector("autoplayChanged:"), to: pane, from: b)
        let m = QuickTimeModel(s)
        #expect(m.speed == 0 && !m.autoplay)
    }

    @Test func speechKeepsVoiceAndRate() throws {
        _ = NSApplication.shared
        let s = store()
        s.set(Double.infinity, for: SpeechKeys.rate)
        #expect(SpeechModel(s).rate == 0.5)
        let pane = SpeechPane(store: s)
        pane.ensureMainView()
        let p = try #require(pane.voicePopup)
        p.selectItem(at: 2)
        NSApp.sendAction(Selector("voiceChanged:"), to: pane, from: p)
        let sl = try #require(pane.rateSlider)
        sl.doubleValue = 0.9
        NSApp.sendAction(Selector("rateChanged:"), to: pane, from: sl)
        let m = SpeechModel(s)
        #expect(m.voice == 2 && m.rate == 0.9)
    }
}
