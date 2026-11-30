// SPDX-License-Identifier: BSD-2-Clause
//
// `NSPasteboard` (PHASE4 S4.1). Each test uses names of its own: pasteboards
// of one name are one, and tests run side by side. None is on a main actor,
// the class being bound to none.

import Foundation
import Testing
@_spi(Otorongo) @testable import AppKit

private func board(_ name: String = #function) -> NSPasteboard { NSPasteboard(name: .init("test " + name)) }

private final class Owner: NSObject, NSPasteboardTypeOwner, @unchecked Sendable {
    var asked: [NSPasteboard.PasteboardType] = []
    var lost = 0
    func pasteboard(_ sender: NSPasteboard, provideDataForType type: NSPasteboard.PasteboardType) {
        asked.append(type)
        // Reading what it is being asked for gets nothing, not itself again.
        #expect(sender.data(forType: type) == nil)
        if type == .string { sender.setString("kept", forType: type) }
    }
    func pasteboardChangedOwner(_ sender: NSPasteboard) { lost += 1 }
}

private final class Provider: NSObject, NSPasteboardItemDataProvider, @unchecked Sendable {
    var asked = 0, finished = 0
    func pasteboard(_ pasteboard: NSPasteboard?, item: NSPasteboardItem,
                    provideDataForType type: NSPasteboard.PasteboardType) {
        asked += 1
        item.setString("provided", forType: type)
    }
    func pasteboardFinishedWithDataProvider(_ pasteboard: NSPasteboard) { finished += 1 }
}

/// A class of an app's own that reads itself from a pasteboard.
private final class Note: NSObject, NSPasteboardReading {
    let text: String
    required init?(pasteboardPropertyList propertyList: Any, ofType type: NSPasteboard.PasteboardType) {
        guard let text = propertyList as? String else { return nil }
        self.text = text
    }
    static func readableTypes(for pasteboard: NSPasteboard) -> [NSPasteboard.PasteboardType] { [.string] }
    static func readingOptions(forType type: NSPasteboard.PasteboardType,
                               pasteboard: NSPasteboard) -> NSPasteboard.ReadingOptions { .asString }
}

/// A window system with another program's selection on it.
private final class System: PasteboardSystem, @unchecked Sendable {
    var published: [[String]] = []
    var data: (@Sendable (String) -> Data?)?
    var offers: [String: String] = [:]
    var reads: [String] = []
    func publish(types: [String], data: @escaping @Sendable (String) -> Data?) {
        published.append(types)
        self.data = data
    }
    func read(type: String) -> Data? {
        reads.append(type)
        return offers[type].map { Data($0.utf8) }
    }
}

struct PasteboardTests {
    @Test func holdsWhatWasWrittenUntilCleared() {
        let pasteboard = board()
        #expect(pasteboard.name.rawValue == "test holdsWhatWasWrittenUntilCleared()")
        let first = pasteboard.clearContents()
        #expect(pasteboard.setString("héllo", forType: .string))
        #expect(pasteboard.setData(Data([1, 2]), forType: .png))
        #expect(pasteboard.changeCount == first, "writing is part of the same change")
        // Every handle of a name is the same pasteboard.
        let other = NSPasteboard(name: pasteboard.name)
        #expect(other.string(forType: .string) == "héllo" && other.types == [.string, .png])
        #expect(other.availableType(from: [.tiff, .png, .string]) == .png)
        #expect(other.clearContents() == first + 1)
        #expect(pasteboard.types == [] && pasteboard.string(forType: .string) == nil)
        #expect(NSPasteboard.general === NSPasteboard.general)
    }

    @Test func keepsAPropertyList() {
        let pasteboard = board()
        pasteboard.clearContents()
        let type = NSPasteboard.PasteboardType("org.otorongo.test.list")
        #expect(pasteboard.setPropertyList(["a", "b"], forType: type))
        #expect(pasteboard.propertyList(forType: type) as? [String] == ["a", "b"])
        pasteboard.setPropertyList("plain", forType: .string)
        #expect(pasteboard.string(forType: .string) == "plain")
        #expect(pasteboard.propertyList(forType: .string) as? String == "plain")
    }

    @Test func asksTheOwnerOnceAndTellsItWhenItLoses() {
        let pasteboard = board(), owner = Owner()
        let count = pasteboard.declareTypes([.string, .rtf], owner: owner)
        #expect(pasteboard.changeCount == count && pasteboard.types == [.string, .rtf])
        #expect(pasteboard.availableType(from: [.rtf]) == .rtf && owner.asked.isEmpty, "asking types reads nothing")
        #expect(pasteboard.string(forType: .string) == "kept")
        #expect(pasteboard.string(forType: .string) == "kept")
        #expect(owner.asked == [.string])
        #expect(pasteboard.addTypes([.html], owner: owner) == count && pasteboard.types == [.string, .rtf, .html])
        pasteboard.clearContents()
        #expect(owner.lost == 1)
    }

    @Test func anItemsProviderGivesWhenAsked() {
        let pasteboard = board(), provider = Provider(), item = NSPasteboardItem()
        item.setDataProvider(provider, forTypes: [.string])
        pasteboard.clearContents()
        #expect(pasteboard.writeObjects([item]))
        #expect(provider.asked == 0)
        #expect(pasteboard.string(forType: .string) == "provided" && item.string(forType: .string) == "provided")
        #expect(provider.asked == 1)
        #expect(!board("another").writeObjects([item]), "an item is on one pasteboard")
        let unread = NSPasteboardItem()
        unread.setDataProvider(provider, forTypes: [.string])
        pasteboard.clearContents()
        #expect(pasteboard.writeObjects([unread]))
        pasteboard.clearContents()
        #expect(provider.finished == 1)
    }

    /// Cocoa code copies and pastes files and text as objects, and casts.
    @Test func writesAndReadsObjects() {
        let pasteboard = board()
        pasteboard.clearContents()
        let a = URL(fileURLWithPath: "/tmp/a b"), b = URL(string: "http://example.org/")!
        #expect(pasteboard.writeObjects([a as NSURL, b as NSURL]))
        #expect(pasteboard.pasteboardItems?.count == 2)
        #expect(pasteboard.readObjects(forClasses: [NSURL.self], options: nil) as? [URL] == [a, b])
        let files = pasteboard.readObjects(forClasses: [NSURL.self],
                                           options: [.urlReadingFileURLsOnly: true]) as? [URL]
        #expect(files == [a])
        #expect(pasteboard.readObjects(forClasses: [NSString.self], options: nil) as? [String]
            == ["/tmp/a b", "http://example.org/"])
        pasteboard.clearContents()
        #expect(pasteboard.writeObjects(["one" as NSString]))
        #expect(pasteboard.canReadObject(forClasses: [NSString.self]))
        #expect(!pasteboard.canReadObject(forClasses: [NSURL.self]))
        #expect(pasteboard.readObjects(forClasses: [NSURL.self, Note.self], options: nil)?
            .compactMap { ($0 as? Note)?.text } == ["one"])
    }

    @Test func publishesToTheSystemAndListsEveryFile() {
        let pasteboard = board(), system = System()
        pasteboard._attach(system)
        pasteboard.clearContents()
        pasteboard.writeObjects([URL(fileURLWithPath: "/a") as NSURL, URL(fileURLWithPath: "/b") as NSURL])
        #expect(system.published.last == ["public.file-url", "public.utf8-plain-text"])
        #expect(system.data?("public.file-url") == Data("file:///a\r\nfile:///b\r\n".utf8))
        #expect(system.data?("public.utf8-plain-text") == Data("/a".utf8))
        #expect(system.reads.isEmpty, "our own is never read from the system")
        pasteboard.clearContents()
        #expect(system.published.last == [])
        #expect(system.data?("public.file-url") == nil)
    }

    @Test func readsAnotherProgramsSelection() {
        let pasteboard = board(), system = System(), owner = Owner()
        pasteboard._attach(system)
        let ours = pasteboard.declareTypes([.string], owner: owner)
        system.offers = ["public.utf8-plain-text": "theirs",
                         "public.file-url": "file:///x\r\nhttp://example.org/\r\nfile:///y\r\n",
                         "public.url": "file:///x\r\nhttp://example.org/\r\nfile:///y\r\n"]
        pasteboard._systemChanged(types: ["public.utf8-plain-text", "public.file-url", "public.url"])
        #expect(pasteboard.changeCount == ours + 1 && owner.lost == 1)
        #expect(pasteboard.types == [.string, .fileURL, .URL])
        #expect(pasteboard.availableType(from: [.string]) == .string)
        #expect(pasteboard.canReadObject(forClasses: [NSString.self]))
        #expect(system.reads.isEmpty, "asking what there is reads nothing")
        #expect(pasteboard.string(forType: .string) == "theirs")
        #expect(pasteboard.string(forType: .fileURL) == "file:///x")
        let urls = pasteboard.readObjects(forClasses: [NSURL.self], options: nil) as? [URL]
        #expect(urls?.map(\.absoluteString) == ["file:///x", "http://example.org/", "file:///y"])
        // It isn't ours to write on until cleared.
        #expect(!pasteboard.setString("mine", forType: .string) && !pasteboard.writeObjects(["mine" as NSString]))
        #expect(pasteboard.addTypes([.html], owner: nil) == 0)
        let stale = pasteboard.pasteboardItems?.first
        pasteboard.clearContents()
        #expect(stale?.string(forType: .string) == nil, "an item of a selection that has gone gives nothing")
        #expect(pasteboard.setString("mine", forType: .string))
        #expect(system.published.last == ["public.utf8-plain-text"])
    }

    /// Off the main thread, and inside a provider, with no lock held.
    @Test func worksFromAnotherThread() {
        let pasteboard = board(), provider = Provider()
        let done = DispatchSemaphore(value: 0)
        nonisolated(unsafe) var read: String?
        Thread.detachNewThread {
            let item = NSPasteboardItem()
            item.setDataProvider(provider, forTypes: [.string])
            pasteboard.clearContents()
            pasteboard.writeObjects([item])
            read = pasteboard.string(forType: .string)
            done.signal()
        }
        #expect(done.wait(timeout: .now() + 0.5) == .success)
        #expect(read == "provided")
    }

    /// A read from another thread gives up on a main thread that doesn't
    /// come, and what comes late is let go.
    @Test func aQuestionForTheMainThreadGivesUp() {
        let queue = DispatchQueue(label: "test.main")
        let post = { (body: @escaping @Sendable () -> Void) in queue.async(execute: body) }
        nonisolated(unsafe) var abandoned: [Int] = []
        let answered: Int? = MainThread.wait(within: 0.5, abandon: { abandoned.append($0) }, post: post) { 7 }
        #expect(answered == 7)
        let blocked = DispatchSemaphore(value: 0)
        queue.async { blocked.wait() }
        let late: Int? = MainThread.wait(within: 0.02, abandon: { abandoned.append($0) }, post: post) { 8 }
        blocked.signal()
        queue.sync {}
        #expect(late == nil && abandoned == [8])
    }
}
