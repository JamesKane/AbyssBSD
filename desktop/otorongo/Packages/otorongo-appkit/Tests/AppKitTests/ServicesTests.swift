// SPDX-License-Identifier: BSD-2-Clause
//
// Services (PHASE5 T6): the menu a registry fills, the responder chain that
// decides what is enabled, a service run with a requestor's selection and
// its result read back, and the provider that answers one. The registry and
// the carrier are the tests' own, so no process or socket is involved.

import Testing
import Foundation
@testable @_spi(Otorongo) import AppKit
@_spi(Otorongo) import OtoIPC

private let text = "public.utf8-plain-text"

private func service(_ title: String, _ message: String, send: [String] = [text], back: [String] = []) -> LaunchWire.Service {
    LaunchWire.Service(application: "a.prov", title: title, message: message, sendTypes: send, returnTypes: back)
}

@MainActor
private func make(_ string: String) -> (NSWindow, NSTextView) {
    _ = freshApp()
    let w = window(NSSize(width: 160, height: 120))
    let tv = NSTextView(frame: NSRect(origin: .zero, size: NSSize(width: 160, height: 120)))
    tv.string = string
    w.contentView?.addSubview(tv)
    w.makeKeyAndOrderFront(nil)
    _ = w.makeFirstResponder(tv)
    return (w, tv)
}

@MainActor
private final class Shouter: NSServicesProviding {
    var asked: [(String, String)] = []
    func performService(_ message: String, pasteboard: NSPasteboard, userData: String) throws {
        asked.append((message, userData))
        guard message == "shout" else { throw NSServiceError("no \(message)") }
        let s = pasteboard.string(forType: .string) ?? ""
        _ = pasteboard.clearContents()
        _ = pasteboard.setString(s.uppercased(), forType: .string)
    }
}

@MainActor @Suite(.serialized) struct ServicesTests {
    @Test func aServiceIsEnabledOnlyWhereSomeResponderTakesItsTypes() {
        let (w, tv) = make("hello")
        NSApp._servicesSource = { [service("Shout", "shout", back: [text]), service("Nothing", "n", send: ["x.y"])] }
        defer { NSApp._servicesSource = nil }
        tv.selectedRange = NSRange(location: 0, length: 0)
        #expect(NSApp._servicesNow().map(\.enabled) == [false, false], "a caret has nothing to send")
        tv.selectedRange = NSRange(location: 0, length: 5)
        #expect(NSApp._servicesNow().map(\.enabled) == [true, false], "only the text type has a requestor")
        tv.isEditable = false
        #expect(NSApp._servicesNow().first?.enabled == false, "read-only can't take the result back")
        withExtendedLifetime(w) {}
    }

    @Test func theMenuIsFilledAsItOpensWithSubmenusFromSlashes() throws {
        let (w, tv) = make("hello")
        tv.selectedRange = NSRange(location: 0, length: 5)
        NSApp._servicesSource = { [service("Edit/Make Shout", "shout"), service("Plain", "p", send: ["x.y"])] }
        defer { NSApp._servicesSource = nil; NSApp.servicesMenu = nil }
        let menu = NSMenu(title: "Services")
        NSApp.servicesMenu = menu
        menu._willShow()
        #expect(menu.items.map(\.title) == ["Edit", "Plain"])
        #expect(menu.items[0].isEnabled && !menu.items[1].isEnabled)
        let leaf = try #require(menu.items[0].submenu?.items.first)
        #expect(leaf.title == "Make Shout" && leaf.isEnabled)
        // Opened again with nothing selected: refilled, not appended to.
        tv.selectedRange = NSRange(location: 0, length: 0)
        menu._willShow()
        #expect(menu.items.count == 2 && !menu.items[0].isEnabled)
        withExtendedLifetime(w) {}
    }

    @Test func noServicesSaysSo() {
        let (w, _) = make("x")
        NSApp._servicesSource = { [] }
        defer { NSApp._servicesSource = nil; NSApp.servicesMenu = nil }
        let menu = NSMenu(title: "Services")
        NSApp.servicesMenu = menu
        menu._willShow()
        #expect(menu.items.map(\.title) == ["No Services Apply"] && !menu.items[0].isEnabled)
        withExtendedLifetime(w) {}
    }

    @Test func choosingAnItemSendsTheSelectionAndReadsTheResultBack() throws {
        let (w, tv) = make("say hello now")
        tv.selectedRange = NSRange(location: 4, length: 5)
        let provider = Shouter()
        var sent: ServiceWire.Request?
        NSApp._servicesSource = { [service("Shout", "shout", back: [text])] }
        NSApp._servicesCarrier = { _, request in
            sent = request
            // What a provider's application does with it.
            return NSApp._provideServiceForTest(provider, request)
        }
        defer { NSApp._servicesSource = nil; NSApp._servicesCarrier = nil; NSApp.servicesMenu = nil }
        let menu = NSMenu(title: "Services")
        NSApp.servicesMenu = menu
        menu._willShow()
        let item = try #require(menu.items.first)
        #expect(NSApp.sendAction(try #require(item.action), to: item.target, from: item))
        #expect(sent?.message == "shout")
        #expect(sent?.items == [.init(type: text, data: Array("hello".utf8))])
        #expect(tv.string == "say HELLO now")
        withExtendedLifetime(w) {}
    }

    @Test func aRefusalLeavesTheTextAndSaysWhy() throws {
        let (w, tv) = make("abc")
        tv.selectedRange = NSRange(location: 0, length: 3)
        let s = service("Bad", "nope", back: [text])
        NSApp._servicesCarrier = { _, request in NSApp._provideServiceForTest(Shouter(), request) }
        defer { NSApp._servicesCarrier = nil }
        let why = NSApp._perform(s, requestor: tv)
        #expect(why == NSServiceError("no nope"))
        #expect(tv.string == "abc")
        #expect(NSApp._perform(s, requestor: nil) != nil)
        withExtendedLifetime(w) {}
    }

    @Test func aSendOnlyServiceTakesNothingBack() {
        let (w, tv) = make("abc")
        tv.selectedRange = NSRange(location: 0, length: 3)
        NSApp._servicesCarrier = { _, _ in .done([.init(type: text, data: Array("ZZZ".utf8))]) }
        defer { NSApp._servicesCarrier = nil }
        #expect(NSApp._perform(service("Look", "look"), requestor: tv) == nil)
        #expect(tv.string == "abc")
        withExtendedLifetime(w) {}
    }

    @Test func theProviderAnswersByMessageAndRefusesWithoutOne() {
        _ = freshApp()
        NSApp.servicesProvider = nil
        #expect(NSApp._provideService(.init(message: "shout")) == .refused("this application provides no services"))
        let p = Shouter()
        NSApp.servicesProvider = p
        defer { NSApp.servicesProvider = nil }
        #expect(NSApp._provideService(.init(message: "shout", userData: "u", items: [.init(type: text, data: Array("ab".utf8))]))
                == .done([.init(type: text, data: Array("AB".utf8))]))
        #expect(p.asked.first?.1 == "u")
        #expect(NSApp._provideService(.init(message: "other")) == .refused("no other"))
    }

    @Test func oldTypeNamesAreTheNewOnes() {
        #expect(ServicesState.type("NSStringPboardType") == text)
        #expect(ServicesState.type("x.y") == "x.y")
    }
}

extension NSApplication {
    /// Run `request` in an application whose provider is `provider`, as the
    /// provider's own process would.
    @MainActor
    func _provideServiceForTest(_ provider: any NSServicesProviding, _ request: ServiceWire.Request) -> ServiceWire.Result {
        let was = servicesProvider
        servicesProvider = provider
        defer { servicesProvider = was }
        return _provideService(request)
    }
}
