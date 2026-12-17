// SPDX-License-Identifier: BSD-2-Clause
//
// oto-finderscene: a Finder window showing what a 10.2 reference shows, for
// otorongo-refcheck's live scenes (PHASE4 S5.6). A development tool, not
// part of the product: the names and dates are the references' own.
//
//   oto-finderscene --scene computer|applications|list|outline|columns|trash
//   oto-finderscene --alert OUT.png     the Empty Trash question's content
//   oto-finderscene --desktop OUT.png   `empty`'s desktop, 1024 × 768, off
//                                       screen (no bar, no Dock)

import Foundation
@_spi(Otorongo) import AppKit
@_spi(Otorongo) import CoreGraphics
import FinderCore

/// What the references' Finder was reading: the same for any thread.
struct ReferenceSource: ContentSource {
    let places = Places(home: FilePath("/Users/jim")!, applications: FilePath("/Applications")!, userName: "Jim Midnite")
    let volumes: [Volume]
    var ports: [PortApplication] { [] }
    var trashContents: [FilePath] { [] }

    var calendar: Calendar {
        var c = Calendar(identifier: .gregorian)
        c.timeZone = TimeZone(identifier: "UTC")!
        return c
    }

    var now: Date { Date(timeIntervalSince1970: TimeInterval(seconds(2002, 8, 20, 12, 0))) }

    private func seconds(_ year: Int, _ month: Int, _ day: Int, _ hour: Int, _ minute: Int) -> Int64 {
        let parts = DateComponents(year: year, month: month, day: day, hour: hour, minute: minute)
        return Int64(calendar.date(from: parts)!.timeIntervalSince1970)
    }

    private func item(_ folder: FilePath, _ name: String, _ kind: FileKind, _ modified: Int64,
                      size: Int64? = nil) -> FileItem {
        FileItem(path: folder.appending(name)!, kind: kind, size: size, modified: modified)
    }

    func listing(_ path: FilePath) throws(FolderListing.Failure) -> FolderListing {
        let today = seconds(2002, 8, 20, 8, 3)
        func old(_ day: Int, _ hour: Int, _ minute: Int) -> Int64 { seconds(2002, 7, day, hour, minute) }
        let applications = places.applications
        let script = applications.appending("AppleScript")!
        var items: [FileItem] = []
        if path == .root {
            // filemanager-7's first column.
            items = ["Applications", "Library", "System", "Users"].map { item(path, $0, .folder, old(29, 1, 13)) }
        } else if path == applications {
            let apps: [(String, Int64)] = [
                ("Acrobat Reader 5.0", today), ("Address Book", old(29, 1, 23)), ("Calculator", old(29, 1, 23)),
                ("Chess", old(29, 1, 7)), ("Clock", old(29, 1, 3)), ("iChat", old(29, 1, 28)),
                ("Image Capture", old(29, 1, 22)), ("iMovie", today), ("Internet Connect", old(29, 1, 11)),
                ("Internet Explorer", old(27, 1, 16)), ("iPhoto", today), ("iTunes", today),
                ("Mail", seconds(2002, 7, 14, 4, 33)), ("Preview", old(29, 1, 26)),
                ("QuickTime Player", old(29, 1, 18)), ("Sherlock", old(29, 1, 18)), ("Stickies", old(29, 1, 18)),
                ("System Preferences", old(29, 1, 18)), ("TextEdit", old(29, 1, 18)), ("Utilities", old(29, 1, 18)),
            ]
            items = apps.map { item(path, $0.0 + ".app", .application, $0.1, size: $0.0 == "iTunes" ? 19_608_000 : nil) }
            items.append(item(path, "AppleScript", .folder, old(29, 1, 13)))
        } else if path == script {
            var examples = item(path, "Example Scripts", .folder, seconds(1976, 4, 1, 5, 24), size: 4096)
            examples.isAlias = true
            items = [examples,
                     item(path, "Script Editor.app", .application, old(29, 1, 13)),
                     item(path, "Script Menu.menu", .document, old(27, 1, 34))]
        }
        return FolderListing(items: items, isCut: false)
    }

    func item(at path: FilePath) -> FileItem? { nil }
    func freeSpace(at path: FilePath) -> Int64? { 1_084_479_242 }
    func iconPlaces(of files: [FilePath], in folder: FilePath, on surface: IconSurface) -> [FilePath: IconPlace] { [:] }
    func device(of path: FilePath, following: Bool) -> UInt64? { nil }
}

/// What the references' Finder was looking at.
@MainActor final class ReferenceSystem: FinderSystem {
    let places = Places(home: FilePath("/Users/jim")!, applications: FilePath("/Applications")!, userName: "Jim Midnite")
    let volumes: [Volume]

    init(disks: [Volume] = [Volume(name: "Mac OS X", icon: "icon.disk", path: nil),
                            Volume(name: "Network", icon: "icon.globe", path: nil)]) {
        volumes = disks
    }

    var calendar: Calendar { ReferenceSource(volumes: []).calendar }
    var now: Date { ReferenceSource(volumes: []).now }

    let ports: [PortApplication] = []
    /// An empty one, nowhere: the references' Trash holds nothing.
    let trash = Trash(home: FilePath("/nonexistent/Trash")!, user: FilePath("/nonexistent")!, uid: 0)
    func setIconPlaces(_ places: [(FilePath, IconPlace)], on surface: IconSurface,
                       then: @escaping @MainActor (Int) -> Void) {}
    var trashSeen: Trash.Seen { trash.unlooked }
    func lookAtTrash(then: @escaping @MainActor () -> Void) {}
    func perform(on paths: [FilePath], _ work: @escaping @Sendable () -> FileResult,
                 then: @escaping @MainActor (FileResult) -> Void) {}
    func refreshPorts(then: @escaping @MainActor () -> Void) {}
    var source: any ContentSource { ReferenceSource(volumes: volumes) }
    func open(_ item: FileItem) {}
}

@MainActor final class Scenes: NSObject, NSApplicationDelegate {
    let name: String
    private let system = ReferenceSystem()
    private var browser: BrowserWindow?

    init(_ name: String) { self.name = name }

    func applicationDidFinishLaunching(_ notification: Notification) {
        let browser: BrowserWindow
        switch name {
        case "computer": browser = BrowserWindow(system: system, place: .computer)
        case "trash": browser = BrowserWindow(system: system, place: .folder(system.places.trash))
        case "columns":
            browser = BrowserWindow(system: system, place: .computer, viewMode: .columns)
            browser.go(.folder(system.places.applications))
        case "applications", "list", "outline":
            // Reached from elsewhere, so Back is lit (filemanager-2).
            browser = BrowserWindow(system: system, place: .computer,
                                    viewMode: name == "applications" ? .icons : .list)
            browser.go(.folder(system.places.applications))
        default:
            FileHandle.standardError.write(Data("oto-finderscene: no scene \(name)\n".utf8))
            exit(2)
        }
        self.browser = browser
        // The reference's window's top left, below the title bar and toolbar.
        browser.window.setFrameOrigin(NSPoint(x: 14, y: 23))
        browser.show()
        if name == "columns" {
            // filemanager-7 has iTunes chosen: its preview shows.
            // Once what it shows is read: the choice is made on it.
            browser.columns.reveal = system.places.applications.appending("iTunes.app")
            // Its person had scrolled the list: Calculator's row is cut at the top.
            browser.columns.startOffsets[1] = 64
        }
        if name == "outline" {
            // Its person had made the names' column wider.
            let columns = browser.listView.outline.tableColumns
            columns[0].width = 351
            browser.listView.outline.tile()
            browser.listView.expand(named: "AppleScript")
        }
    }
}

/// The desktop with `empty`'s one disk, as a PNG.
@MainActor func shootDesktop(_ out: String) -> Int32 {
    let app = NSApplication.shared
    app._backend = OffscreenBackendProvider()
    let system = ReferenceSystem(disks: [Volume(name: "Mac OS X", icon: "icon.disk", path: nil)])
    let finder = FinderApp(system: system)
    let size = NSRect(x: 0, y: 0, width: 1024, height: 768)
    let window = NSWindow(contentRect: size, styleMask: [], backing: .buffered, defer: false)
    let view = DesktopView(frame: size)
    window.contentView = view
    finder.show(desktop: view)
    window.orderFront(nil)
    window.display()
    guard let png = (window._backend as? OffscreenWindowBackend)?.image?.pngData(),
          FileManager.default.createFile(atPath: out, contents: png) else { return 1 }
    return 0
}

let arguments = CommandLine.arguments
/// The Empty Trash question's content, as a PNG, off screen.
@MainActor func shootAlert(_ out: String) -> Int32 {
    NSApplication.shared._backend = OffscreenBackendProvider()
    guard let png = FinderApp.emptyTrashQuestion() else { return 1 }
    return FileManager.default.createFile(atPath: out, contents: png) ? 0 : 1
}

if arguments.count == 3, arguments[1] == "--alert" {
    exit(MainActor.assumeIsolated { shootAlert(arguments[2]) })
}
if arguments.count == 3, arguments[1] == "--desktop" {
    exit(MainActor.assumeIsolated { shootDesktop(arguments[2]) })
}
guard arguments.count == 3, arguments[1] == "--scene" else {
    FileHandle.standardError.write(Data("usage: oto-finderscene --scene NAME\n".utf8))
    exit(2)
}
MainActor.assumeIsolated {
    let scenes = Scenes(arguments[2])
    NSApplication.shared.delegate = scenes
    withExtendedLifetime(scenes) { NSApplication.shared.run() }
}
