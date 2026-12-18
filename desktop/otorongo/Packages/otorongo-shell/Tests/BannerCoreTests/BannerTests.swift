// SPDX-License-Identifier: BSD-2-Clause
//
// The notification banners (PHASE4 S7.N): the cards' layout and stacking as
// pure rules, the window that follows them, what a click says, and the
// stack's golden. The look is composed (refcheck/notification-banner-
// composed.md), so the golden freezes it; it judges nothing.

import Testing
import Foundation
@_spi(Otorongo) import AppKit
@_spi(Otorongo) import CoreGraphics
@_spi(Otorongo) import OtoIPC
import WaylandClient
@testable import BannerCore

/// Six points to a character, whatever it is, so the rules are tested apart
/// from any font.
private let fixed: BannerMeasure = { text, _, _ in CGFloat(text.count) * 6 }

private func post(_ id: UInt32, _ summary: String = "Hi", body: String = "",
                  actions: [NotificationWire.Action] = []) -> NotificationWire.Post {
    NotificationWire.Post(id: id, summary: summary, body: body, actions: actions)
}

@Suite struct BannerLayoutTests {
    @Test func aCardIsAsHighAsItsWordsAndButtonsNeed() {
        let plain = BannerCard(post(1), measure: fixed)
        #expect(plain.size.height == 64, "an icon's height and its padding, for a card of one line")
        let tall = BannerCard(post(1, body: "a b c"), measure: fixed)
        #expect(tall.body == ["a b c"])
        let buttons = BannerCard(post(1, body: "x", actions: [.init(key: "ok", label: "OK")]), measure: fixed)
        #expect(buttons.buttons.count == 1)
        #expect(buttons.size.height > plain.size.height)
        #expect(buttons.buttons[0].frame.maxX == BannerMetrics.cardWidth - BannerMetrics.padding)
        #expect(buttons.buttons[0].frame.maxY <= buttons.size.height)
    }

    @Test func theDefaultActionIsTheCardsClickAndNoButton() {
        let c = BannerCard(post(1, actions: [.init(key: "default", label: "Go"), .init(key: "a", label: "A"),
                                             .init(key: "b", label: ""), .init(key: "c", label: "C")]), measure: fixed)
        #expect(c.buttons.map(\.key) == ["a", "c"], "an action with no label has no button either")
        let many = BannerCard(post(1, actions: (0..<4).map { .init(key: "k\($0)", label: "L\($0)") }), measure: fixed)
        #expect(many.buttons.count == BannerMetrics.maxButtons)
        // Left to right in the order given, the last at the right.
        #expect(many.buttons.map(\.key) == ["k0", "k1", "k2"])
        #expect(many.buttons[0].frame.maxX < many.buttons[1].frame.minX)
    }

    @Test func wordsBreakAtSpacesToThreeLinesWithAnEllipsis() {
        // 246 points of room, 41 characters of 6.
        let word = String(repeating: "w", count: 9)
        let text = Array(repeating: word, count: 14).joined(separator: " ")
        let lines = BannerCard.wrap(text, fixed)
        #expect(lines.count == BannerMetrics.maxBodyLines)
        #expect(lines.allSatisfy { fixed($0, 11, false) <= BannerMetrics.textWidth })
        #expect(lines.last?.hasSuffix("…") == true)
        #expect(BannerCard.wrap("one\ntwo", fixed) == ["one", "two"], "a newline breaks")
        let long = String(repeating: "x", count: 100)
        #expect(BannerCard.wrap(long, fixed).first?.hasSuffix("…") == true, "a word with no spaces is cut")
        #expect(BannerCard.wrap("", fixed).isEmpty)
    }

    @Test func aLongSummaryIsCutToOneLine() {
        let c = BannerCard(post(1, String(repeating: "s", count: 200)), measure: fixed)
        #expect(c.summary.hasSuffix("…") && fixed(c.summary, 13, true) <= BannerMetrics.textWidth)
    }
}

@Suite struct BannerModelTests {
    @Test func theNewestIsAtTheTopAndAReplacementKeepsItsPlace() {
        let m = BannerModel(measure: fixed)
        m.post(post(1, "one")); m.post(post(2, "two")); m.post(post(3, "three"))
        #expect(m.placed.map(\.id) == [3, 2, 1])
        m.post(post(2, "deux"))
        #expect(m.placed.map(\.id) == [3, 2, 1])
        #expect(m.placed[1].card.summary == "deux")
        // From the top, a gap between, margins about.
        #expect(m.placed[0].frame.minY == BannerMetrics.margin)
        #expect(m.placed[1].frame.minY == m.placed[0].frame.maxY + BannerMetrics.gap)
        #expect(m.surfaceSize.width == BannerMetrics.cardWidth + 2 * BannerMetrics.margin)
        #expect(m.surfaceSize.height == m.placed[2].frame.maxY + BannerMetrics.margin)
    }

    @Test func onlyAFewShowAndTheRestWaitTheirTurn() {
        let m = BannerModel(measure: fixed)
        for i in 1...7 { m.post(post(UInt32(i))) }
        #expect(m.placed.count == BannerMetrics.maxVisible && m.waiting == 2)
        #expect(m.placed.map(\.id) == [7, 6, 5, 4, 3])
        m.remove(6)
        #expect(m.placed.map(\.id) == [7, 5, 4, 3, 2], "the next to come shows")
        #expect(m.waiting == 1)
        #expect(!m.remove(99))
    }

    @Test func nothingIsNoSurface() {
        let m = BannerModel(measure: fixed)
        #expect(m.surfaceSize == .zero && m.inputRects.isEmpty)
        m.post(post(1))
        m.remove(1)
        #expect(m.surfaceSize == .zero)
    }

    @Test func aPointIsACardAButtonOrNothing() throws {
        let m = BannerModel(measure: fixed)
        m.post(post(1, actions: [.init(key: "go", label: "Go")]))
        let p = try #require(m.placed.first)
        let button = try #require(p.card.buttons.first)
        let inside = CGPoint(x: p.frame.minX + button.frame.midX, y: p.frame.minY + button.frame.midY)
        #expect(m.hit(inside) == .button(1, "go"))
        #expect(m.hit(CGPoint(x: p.frame.minX + 5, y: p.frame.minY + 5)) == .card(1))
        #expect(m.hit(CGPoint(x: 2, y: 2)) == nil, "the margin is clear")
        #expect(m.hit(CGPoint(x: p.frame.midX, y: p.frame.maxY + 3)) == nil)
    }
}

@MainActor @Suite struct BannerWindowTests {
    private func rig() -> (Banner, [String]) {
        NSApplication.shared._backend = OffscreenBackendProvider()
        return (Banner(), [])
    }

    private func click(_ banner: Banner, at p: CGPoint) {
        // The window's coordinates run up from its bottom; the model's down.
        let up = NSPoint(x: p.x, y: banner.window.frame.height - p.y)
        for type in [NSEvent.EventType.leftMouseDown, .leftMouseUp] {
            banner.window.sendEvent(NSEvent.mouseEvent(with: type, location: up, modifierFlags: [], timestamp: 0,
                                                       windowNumber: banner.window.windowNumber, context: nil,
                                                       eventNumber: 0, clickCount: 1, pressure: 1)!)
        }
    }

    @Test func theWindowFollowsTheStackAndGoesWhenItIsEmpty() throws {
        let (banner, _) = rig()
        var lines: [String] = []
        banner.trace = { lines.append($0) }
        #expect(banner.handle(try #require(NotificationWire.message(post: post(1, "One")))))
        #expect(banner.window.frame.size == NSSize(width: banner.model.surfaceSize.width,
                                                   height: banner.model.surfaceSize.height))
        #expect(banner.window.isVisible)
        #expect(banner.handle(NotificationWire.message(close: 1)))
        #expect(!banner.window.isVisible)
        #expect(lines.first == "show 1 One")
        #expect(lines.contains("close 1"))
        #expect(!banner.handle(NotificationWire.dismissed(id: 1)), "a message to a banner that makes no sense")
        #expect(banner.handle(NotificationWire.message(close: 77)), "closing what isn't there is fine")
    }

    @Test func aClickOnTheCardDismissesAndOnAButtonInvokes() throws {
        let (banner, _) = rig()
        var reports: [NotificationWire.Report] = []
        banner.onReport = { reports.append($0) }
        banner.show(post(1, actions: [.init(key: "go", label: "Go")]))
        banner.show(post(2))
        let top = banner.model.placed[0], second = banner.model.placed[1]
        let button = try #require(second.card.buttons.first)
        click(banner, at: CGPoint(x: second.frame.minX + button.frame.midX, y: second.frame.minY + button.frame.midY))
        #expect(reports == [.invoked(id: 1, action: "go")])
        #expect(banner.model.count == 2, "the bridge says whether it goes")
        click(banner, at: CGPoint(x: top.frame.minX + 10, y: top.frame.minY + 10))
        #expect(reports.last == .dismissed(id: 2))
        #expect(banner.model.ids == [1])
        // The margin takes nothing.
        click(banner, at: CGPoint(x: 1, y: 1))
        #expect(reports.count == 2)
    }

    @Test func theStackMatchesItsGolden() throws {
        let model = BannerModel(measure: BannerView.measure)
        for p in try #require(BannerScenes.posts(named: "stack")) { model.post(p) }
        let size = model.surfaceSize
        NSApplication.shared._backend = OffscreenBackendProvider()
        let window = NSWindow(contentRect: NSRect(x: 0, y: 0, width: size.width, height: size.height), styleMask: [],
                              backing: .buffered, defer: false)
        window.backgroundColor = .clear
        window.contentView = BannerView(model: model, frame: NSRect(x: 0, y: 0, width: size.width, height: size.height))
        window.orderFront(nil)
        window.display()
        let image = try #require((window._backend as? OffscreenWindowBackend)?.image)
        let dir = URL(fileURLWithPath: #filePath).deletingLastPathComponent().appendingPathComponent("Goldens")
        let file = dir.appendingPathComponent("banner-stack.png")
        if ProcessInfo.processInfo.environment["OTO_GOLDEN_UPDATE"] == "banner" {
            try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
            try #require(image.pngData()).write(to: file)
            return
        }
        let golden = try #require(CGImage.decodePNG(try Data(contentsOf: file)), "missing golden banner-stack.png")
        #expect(image.width == golden.width && image.height == golden.height)
        let a = [UInt8](image.dataProvider!.data!), b = [UInt8](golden.dataProvider!.data!)
        var worst = 0
        for y in 0..<min(image.height, golden.height) {
            for x in 0..<min(image.width, golden.width) * 4 {
                worst = max(worst, abs(Int(a[y * image.bytesPerRow + x]) - Int(b[y * golden.bytesPerRow + x])))
            }
        }
        #expect(worst <= 1, "the banners differ from their golden")
    }
}
