// SPDX-License-Identifier: BSD-2-Clause
//
// NSWorkspace and NSRunningApplication (PHASE4 S5.5), over a system the test
// speaks for: it sends the listings, says what each process is, and decides
// when that answer comes.

import Foundation
import Testing
@_spi(Otorongo) import OtoIPC
@_spi(Otorongo) @testable import AppKit

/// The system under a center. Everything is on the test's thread.
private final class FakeSystem: @unchecked Sendable {
    var changed: (@MainActor ([_ListedApplication]) -> Void)?
    /// The listing sent as the center starts; nil is a system that lists
    /// nothing.
    var first: [_ListedApplication]? = []
    /// What `lsd` knows, by process.
    var known: [Int32: LaunchWire.Application] = [:]
    var lsdAnswers = true
    var asked: [[Int32]] = []
    /// Work for other threads, held until the test runs it.
    var later: [@Sendable () -> Void] = []
    var holdsWork = false
    var launches: [LaunchWire.Target] = []
    var launchedWith: [[String]] = []
    /// What opens a file, by its extension; which processes take files; and
    /// what the Finder was asked to show.
    var handlers: [String: Int32] = [:]
    var takesFiles: Set<Int32> = []
    /// What a process says in refusing files, by process.
    var refusals: [Int32: String] = [:]
    var delivered: [String] = []
    /// What the Finder answers when waited for.
    var finderAnswer: _Delivery = .taken
    var finderPID: Int32? = 700
    var shownByWaiting: [String]?
    var shownInFinder: [String]?
    var finderRuns = true
    var pauses = 0
    /// Done at the next pause: an application finishing its launch.
    var duringPause: (() -> Void)?
    var nextProcess: Int32 = 900
    var gone: Set<Int32> = []
    var quits: [Int32] = [], reopens: [Int32] = [], kills: [Int32] = []
    /// Processes now running another program than the fixture's.
    var programs: [Int32: String] = [:]
    var ownReopens = 0
    /// Whether the test is on the application's thread; what is sent there
    /// from elsewhere is held until the test runs it.
    var atHome = true
    var forHome: [@MainActor @Sendable () -> Void] = []
    /// Done while the next launch is under way.
    var duringLaunch: (() -> Void)?

    var system: _WorkspaceSystem {
        _WorkspaceSystem(
            watch: { [self] changed in
                self.changed = changed
                guard let first else { return false }
                changed(first)
                return true
            },
            isHome: { [self] in atHome },
            onHome: { [self] body in
                if atHome { MainActor.assumeIsolated(body) } else { forHome.append(body) }
            },
            inBackground: { [self] body in
                if holdsWork { later.append(body) } else { body() }
            },
            identify: { [self] pids, _ in
                asked.append(pids)
                guard lsdAnswers else { return nil }
                return known.filter { pids.contains($0.key) }
            },
            find: { [self] target in
                switch target {
                case .path(let path): return known.values.first { $0.path == path }
                case .identifier(let id): return known.values.first { $0.identifier == id }
                default: return nil
                }
            },
            launch: { [self] target, files in
                launches.append(target)
                launchedWith.append(files)
                let then = duringLaunch
                duringLaunch = nil
                then?()
                return [nextProcess]
            },
            handler: { [self] path in handlers[(path as NSString).pathExtension].flatMap { known[$0] } },
            deliver: { [self] pid, files in
                if let why = refusals[pid] { return .failed(why) }
                guard takesFiles.contains(pid) else { return .noService }
                delivered += files.map { "\(pid) \($0)" }
                return .taken
            },
            finderProcess: { [self] in finderPID },
            showInFinder: { [self] folders in
                guard finderRuns else { return false }
                shownInFinder = folders
                return true
            },
            showInFinderAndWait: { [self] folders in
                shownByWaiting = folders
                return finderAnswer
            },
            pause: { [self] _ in
                pauses += 1
                let then = duringPause
                duringPause = nil
                then?()
            },
            executable: { [self] pid in gone.contains(pid) ? nil : programs[pid] ?? "/bin/program\(pid)" },
            processExists: { [self] pid in !gone.contains(pid) },
            quit: { [self] pid, _ in quits.append(pid); return true },
            reopen: { [self] pid in reopens.append(pid) },
            reopenOwn: { [self] in ownReopens += 1 },
            ownState: { nil },
            later: { body in MainActor.assumeIsolated(body) },
            kill: { [self] pid in kills.append(pid); return true })
    }

    func runWork() {
        let work = later
        later = []
        for body in work { body() }
    }

    func knows(_ pid: Int32, _ identifier: String, accessory: Bool = false) {
        known[pid] = LaunchWire.Application(identifier: identifier, name: identifier.capitalized,
                                            path: "/Applications/\(identifier).app", isAccessory: accessory)
    }
}

private func listed(_ app: UInt32, _ pid: Int32, active: Bool = false, hidden: Bool = false) -> _ListedApplication {
    _ListedApplication(app: app, processID: pid, appID: "id\(app)", isHidden: hidden, isActive: active)
}

/// What the center posted, as "launch edit", in order.
private final class Heard: @unchecked Sendable {
    var all: [String] = []
    private var tokens: [any NSObjectProtocol] = []
    private let center: NotificationCenter

    init(_ center: NotificationCenter) {
        self.center = center
        for (name, word) in [(NSWorkspace.didLaunchApplicationNotification, "launch"),
                             (NSWorkspace.didTerminateApplicationNotification, "terminate"),
                             (NSWorkspace.didActivateApplicationNotification, "activate"),
                             (NSWorkspace.didDeactivateApplicationNotification, "deactivate"),
                             (NSWorkspace.didHideApplicationNotification, "hide"),
                             (NSWorkspace.didUnhideApplicationNotification, "unhide")] {
            tokens.append(center.addObserver(forName: name, object: nil, queue: nil) { [weak self] note in
                let application = note.userInfo?[NSWorkspace.applicationUserInfoKey] as? NSRunningApplication
                self?.all.append("\(word) \(application?.bundleIdentifier ?? "?")")
            })
        }
    }

    deinit { for t in tokens { center.removeObserver(t) } }

    func take() -> [String] {
        defer { all = [] }
        return all
    }
}

@MainActor @Suite struct WorkspaceTests {
    private func make(_ system: FakeSystem) -> (NSWorkspace, _WorkspaceCenter) {
        let center = _WorkspaceCenter(system: system.system, ownProcess: 50)
        return (NSWorkspace(center: center), center)
    }

    /// Mac code reads a bundle identifier from the first list it is given.
    @Test func theFirstReadKnowsWhatIsRunningAndTellsNothing() {
        let system = FakeSystem()
        system.knows(100, "edit"); system.knows(101, "draw")
        system.first = [listed(1, 100), listed(2, 101, active: true), listed(3, 50)]
        let (workspace, center) = make(system)
        let heard = Heard(center.notifications)
        let running = workspace.runningApplications
        #expect(running.map(\.bundleIdentifier).prefix(2) == ["edit", "draw"])
        #expect(running.map(\.processIdentifier) == [100, 101, 50])
        #expect(running[0].localizedName == "Edit" && running[0].bundleURL?.path == "/Applications/edit.app")
        #expect(running[0].executableURL?.path == "/bin/program100")
        #expect(workspace.frontmostApplication == running[1] && running[1].isActive && running[1].ownsMenuBar)
        // This application is the one known as itself, and `lsd` isn't asked.
        #expect(running[2] === center.current)
        #expect(system.asked == [[100, 101]] && heard.all.isEmpty)
    }

    @Test func launchingChangingAndQuittingAreToldOnce() {
        let system = FakeSystem()
        system.knows(100, "edit"); system.knows(101, "draw")
        system.first = [listed(1, 100, active: true)]
        let (workspace, center) = make(system)
        let edit = workspace.runningApplications[0]
        let heard = Heard(center.notifications)
        system.holdsWork = true
        system.changed?([listed(1, 100), listed(2, 101, active: true)])
        // Not listed until it is known, and nothing said of it.
        #expect(workspace.runningApplications == [edit])
        #expect(heard.take() == ["deactivate edit"])
        system.runWork()
        #expect(heard.take() == ["launch draw", "activate draw"])
        let draw = workspace.runningApplications[1]
        #expect(draw.bundleIdentifier == "draw" && draw.isActive && draw.isFinishedLaunching)

        system.changed?([listed(1, 100, hidden: true), listed(2, 101, active: true)])
        #expect(heard.take() == ["hide edit"] && edit.isHidden)
        system.changed?([listed(1, 100, active: true), listed(2, 101)])
        #expect(heard.take() == ["deactivate draw", "unhide edit", "activate edit"])

        system.changed?([listed(2, 101, active: true)])
        #expect(heard.take() == ["deactivate edit", "terminate edit", "activate draw"])
        #expect(edit.isTerminated && !edit.isActive && !draw.isTerminated)
        // The object still says what it was.
        #expect(edit.bundleIdentifier == "edit" && workspace.runningApplications == [draw])
    }

    /// A process's number is used again; an application's number isn't.
    @Test func aNewApplicationInAnOldProcessNumberIsAnother() {
        let system = FakeSystem()
        system.knows(100, "edit")
        system.first = [listed(1, 100)]
        let (workspace, _) = make(system)
        let old = workspace.runningApplications[0]
        system.changed?([])
        system.changed?([listed(2, 100)])
        let new = workspace.runningApplications[0]
        #expect(old != new && old.isTerminated && !new.isTerminated)
        #expect(!old.terminate() && !old.forceTerminate() && system.quits.isEmpty && system.kills.isEmpty)
    }

    @Test func anApplicationThatQuitsBeforeItIsKnownIsNeverTold() {
        let system = FakeSystem()
        let (workspace, center) = make(system)
        #expect(workspace.runningApplications.isEmpty)
        let heard = Heard(center.notifications)
        system.knows(100, "brief")
        system.holdsWork = true
        system.changed?([listed(1, 100)])
        system.changed?([])
        system.runWork()
        #expect(workspace.runningApplications.isEmpty && heard.all.isEmpty)
    }

    @Test func withoutLsdItIsListedByItsProgramAndKnownLater() {
        let system = FakeSystem()
        system.knows(100, "edit")
        system.lsdAnswers = false
        system.first = [listed(1, 100)]
        let (workspace, center) = make(system)
        let edit = workspace.runningApplications[0]
        #expect(edit.bundleIdentifier == nil && edit.localizedName == "program100")
        let heard = Heard(center.notifications)
        system.lsdAnswers = true
        system.changed?([listed(1, 100, active: true)])
        #expect(edit.bundleIdentifier == "edit" && workspace.runningApplications == [edit])
        // Told at once, without waiting to ask again, and not launched again.
        #expect(heard.all == ["activate ?"])
        let asked = system.asked.count
        system.changed?([listed(1, 100)])
        #expect(system.asked.count == asked, "once known, not asked again")
    }

    /// Apple posts no launch or termination for an accessory application.
    @Test func anAccessoryApplicationComesAndGoesUntold() {
        let system = FakeSystem()
        system.knows(100, "extra", accessory: true)
        let (workspace, center) = make(system)
        _ = workspace.runningApplications
        let heard = Heard(center.notifications)
        system.changed?([listed(1, 100)])
        #expect(workspace.runningApplications.first?.activationPolicy == .accessory)
        system.changed?([])
        #expect(heard.all.isEmpty)
    }

    @Test func onlyThisApplicationCanBeActivatedOrHiddenFromHere() {
        let system = FakeSystem()
        system.knows(100, "edit"); system.knows(1, "init")
        system.first = [listed(1, 100), listed(2, 1), listed(3, 0)]
        let (workspace, _) = make(system)
        let all = workspace.runningApplications
        let edit = all[0]
        #expect(!edit.activate() && !edit.hide() && !edit.unhide())
        #expect(edit.terminate() && system.quits == [100])
        #expect(edit.forceTerminate() && system.kills == [100])
        // Never process 1, nor 0, which is a whole group.
        for other in all.dropFirst() {
            #expect(!other.terminate() && !other.forceTerminate())
        }
        #expect(all[2].processIdentifier == -1 && system.quits == [100] && system.kills == [100])
    }

    @Test func withNothingToListItOnlyThisApplicationRuns() {
        let system = FakeSystem()
        system.first = nil
        let (workspace, center) = make(system)
        #expect(workspace.runningApplications == [center.current])
        #expect(center.current.processIdentifier == 50 && !center.current.isTerminated)
        #expect(center.application(process: 50) == center.current && center.application(process: 51) == nil)
    }

    private final class Opened: @unchecked Sendable {
        var application: NSRunningApplication?
        var error: (any Error)?
    }

    private func open(_ workspace: NSWorkspace, _ path: String, another: Bool = false) -> Opened {
        let result = Opened()
        let configuration = NSWorkspace.OpenConfiguration()
        configuration.createsNewApplicationInstance = another
        workspace.openApplication(at: URL(fileURLWithPath: path), configuration: configuration) {
            result.application = $0
            result.error = $1
        }
        return result
    }

    @Test func openingARunningApplicationReopensItAndAnotherIsStarted() throws {
        let system = FakeSystem()
        system.knows(100, "edit")
        system.first = [listed(1, 100)]
        let (workspace, _) = make(system)
        let edit = workspace.runningApplications[0]
        let again = open(workspace, "/Applications/edit.app")
        #expect(again.application == edit && system.reopens == [100] && system.launches.isEmpty)
        let second = open(workspace, "/Applications/edit.app", another: true)
        let started = try #require(second.application)
        #expect(started != edit && started.processIdentifier == 900 && started.bundleIdentifier == "edit")
        #expect(system.launches == [.path("/Applications/edit.app")])
        // What was handed back is what comes to be listed.
        #expect(!started.isTerminated && !started.isFinishedLaunching)
        system.knows(900, "edit")
        system.changed?([listed(1, 100), listed(2, 900)])
        #expect(workspace.runningApplications[1] == started && started.isFinishedLaunching)
    }

    @Test func whatWasStartedAndDiedUnlistedHasTerminated() throws {
        let system = FakeSystem()
        system.knows(100, "edit")
        system.known[100] = LaunchWire.Application(identifier: "edit", name: "Edit", path: "/A/edit.app")
        let (workspace, _) = make(system)
        let started = try #require(open(workspace, "/A/edit.app").application)
        #expect(!started.isTerminated)
        system.gone = [900]
        #expect(started.isTerminated && !started.terminate())
    }

    /// A listed process can end while its application stays, and its number
    /// be used again: what isn't the program that was identified is not
    /// signalled.
    @Test func aProcessThatIsNoLongerTheApplicationsIsNotSignalled() {
        let system = FakeSystem()
        system.knows(100, "edit"); system.knows(101, "draw")
        system.first = [listed(1, 100), listed(2, 101)]
        let (workspace, _) = make(system)
        let all = workspace.runningApplications
        system.programs[100] = "/usr/bin/somebody-else"
        system.gone = [101]
        for application in all {
            #expect(!application.terminate() && !application.forceTerminate())
        }
        #expect(system.quits.isEmpty && system.kills.isEmpty)
        // And listing it again doesn't take the stranger for it.
        system.changed?([listed(1, 100, active: true), listed(2, 101)])
        #expect(all[0].executableURL?.path == "/bin/program100" && !all[0].forceTerminate())
    }

    @Test func theProcessAnApplicationIsListedByCanChange() {
        let system = FakeSystem()
        system.knows(100, "edit")
        system.first = [listed(1, 100)]
        let (workspace, _) = make(system)
        let edit = workspace.runningApplications[0]
        system.changed?([listed(1, 102)])
        #expect(workspace.runningApplications == [edit] && edit.processIdentifier == 102)
        #expect(edit.bundleIdentifier == "edit" && edit.executableURL?.path == "/bin/program102")
        #expect(edit.forceTerminate() && system.kills == [102])
        // With none left connected that is known, there is nothing to signal.
        system.changed?([listed(1, 0)])
        #expect(edit.processIdentifier == -1 && !edit.forceTerminate() && system.kills == [102])
    }

    /// Something opened that was never listed under its process leaves
    /// nothing for a later one in that number to be taken for.
    @Test func whatWasStartedAndGoneIsNotTakenForALaterApplication() throws {
        let system = FakeSystem()
        system.knows(100, "edit")
        let (workspace, _) = make(system)
        let started = try #require(open(workspace, "/Applications/edit.app").application)
        system.gone = [900]
        system.changed?([])
        system.gone = []
        system.known = [:]
        system.changed?([listed(4, 900)])
        let stranger = try #require(workspace.runningApplications.first)
        #expect(stranger != started && stranger.bundleIdentifier == nil && started.isTerminated)
    }

    @Test func openingTwiceBeforeItIsListedStartsOne() throws {
        let system = FakeSystem()
        system.knows(100, "edit")
        let (workspace, _) = make(system)
        system.holdsWork = true
        let first = open(workspace, "/Applications/edit.app")
        let second = open(workspace, "/Applications/edit.app")
        system.runWork()
        system.runWork()
        #expect(system.launches.count == 1)
        let started = try #require(first.application)
        #expect(second.application == started)
        // And once it has started but isn't listed yet.
        system.holdsWork = false
        #expect(open(workspace, "/Applications/edit.app").application == started && system.launches.count == 1)
        // One that has died is started afresh.
        system.gone = [900]
        system.nextProcess = 901
        #expect(open(workspace, "/Applications/edit.app").application != started && system.launches.count == 2)
    }

    /// A second connection of this process's (a library's own) is not a
    /// second application, and its going is not this one's end.
    /// A first read elsewhere starts the listing on the application's
    /// thread, once, and has only this application until it has.
    @Test func aFirstReadOffItsThreadStartsTheListingThere() {
        let system = FakeSystem()
        system.knows(100, "edit")
        system.first = [listed(1, 100)]
        system.atHome = false
        let (workspace, center) = make(system)
        let early = workspace.runningApplications
        // Asked for there, and nothing started here.
        #expect(system.changed == nil && !system.forHome.isEmpty)
        #expect(early == [center.current])
        system.atHome = true
        let waiting = system.forHome
        system.forHome = []
        for body in waiting { body() }
        #expect(workspace.runningApplications.map(\.bundleIdentifier) == ["edit"] && system.forHome.isEmpty)
    }

    @Test func openingWhileItIsBeingStartedWaitsForTheFirst() throws {
        let system = FakeSystem()
        system.knows(100, "edit")
        let (workspace, _) = make(system)
        var second: Opened?
        system.duringLaunch = {
            MainActor.assumeIsolated { second = self.open(workspace, "/Applications/edit.app") }
            #expect(second?.application == nil && second?.error == nil, "not answered yet")
        }
        let first = open(workspace, "/Applications/edit.app")
        let started = try #require(first.application)
        #expect(second?.application == started && system.launches.count == 1)
    }

    @Test func thisApplicationIsListedOnceAndNeverEndsInItsOwnList() {
        let system = FakeSystem()
        system.first = [listed(1, 50), listed(2, 50, active: true)]
        let (workspace, center) = make(system)
        #expect(workspace.runningApplications == [center.current] && center.current.isActive)
        let heard = Heard(center.notifications)
        system.changed?([listed(1, 50, active: true)])
        system.changed?([listed(2, 50, active: true)])
        #expect(heard.all.isEmpty && !center.current.isTerminated)
        #expect(workspace.runningApplications == [center.current])
    }

    @Test func openingThisApplicationReopensIt() {
        let system = FakeSystem()
        system.known[7] = LaunchWire.Application(identifier: "self", name: "Self", path: "/A/self.app")
        let center = _WorkspaceCenter(system: system.system, ownProcess: 50,
                                      ownIdentity: _ApplicationIdentity(bundleIdentifier: "self"))
        let result = open(NSWorkspace(center: center), "/A/self.app")
        #expect(result.application == center.current && system.ownReopens == 1 && system.launches.isEmpty)
    }

    /// Whatever was said of a launch is said of its end.
    @Test func aLaunchToldIsAlwaysToldToEnd() {
        let system = FakeSystem()
        system.knows(100, "extra", accessory: true)
        let (workspace, center) = make(system)
        _ = workspace.runningApplications
        let heard = Heard(center.notifications)
        system.lsdAnswers = false
        system.changed?([listed(1, 100)])
        system.lsdAnswers = true
        system.changed?([listed(1, 100, active: true)])
        system.changed?([])
        #expect(heard.all.filter { $0.hasPrefix("launch") }.count == 1)
        #expect(heard.all.filter { $0.hasPrefix("terminate") }.count == 1, "\(heard.all)")
    }

    /// A folder goes to the Finder; a document to what opens its type, given
    /// to it where it runs and takes files, else started with it.
    @Test func foldersAndDocumentsGoWhereTheyBelong() throws {
        let root = NSTemporaryDirectory() + "oto-open-\(getpid())-\(UInt32.random(in: 0..<UInt32.max))"
        try FileManager.default.createDirectory(atPath: root + "/Folder", withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(atPath: root) }
        for name in ["a.txt", "b.xyz"] { try Data().write(to: URL(fileURLWithPath: root + "/" + name)) }
        let system = FakeSystem()
        system.knows(100, "edit")
        system.handlers = ["txt": 100]
        let (workspace, _) = make(system)
        #expect(workspace.open(URL(fileURLWithPath: root + "/Folder")) && system.shownInFinder == [root + "/Folder"])
        system.finderRuns = false
        #expect(!workspace.open(URL(fileURLWithPath: root + "/Folder")))
        #expect(!workspace.open(URL(fileURLWithPath: root + "/b.xyz")))
        #expect(!workspace.open(URL(fileURLWithPath: root + "/missing.txt")))
        #expect(system.launches.isEmpty)
        #expect(workspace.urlForApplication(toOpen: URL(fileURLWithPath: root + "/a.txt"))?.path
                == "/Applications/edit.app")
        // Not running: started with the file.
        #expect(workspace.open(URL(fileURLWithPath: root + "/a.txt")))
        #expect(system.launches == [.path("/Applications/edit.app")] && system.launchedWith == [[root + "/a.txt"]])
        // Running, with a service: handed over.
        system.takesFiles = [900]
        #expect(workspace.open(URL(fileURLWithPath: root + "/a.txt")))
        #expect(system.delivered == ["900 \(root)/a.txt"] && system.launches.count == 1)
        // A bundle without its service yet is waited for, not started again.
        system.takesFiles = []
        system.duringPause = { system.takesFiles = [900] }
        system.delivered = []
        #expect(workspace.open(URL(fileURLWithPath: root + "/a.txt")))
        #expect(system.pauses == 1 && system.delivered.count == 1 && system.launches.count == 1)
        // A pipe is no document: nothing is given one.
        #expect(mkfifo(root + "/pipe.txt", 0o600) == 0)
        #expect(!workspace.open(URL(fileURLWithPath: root + "/pipe.txt")))
        #expect(workspace.urlForApplication(toOpen: URL(fileURLWithPath: root + "/pipe.txt")) == nil)
        #expect(workspace.urlForApplication(toOpen: URL(fileURLWithPath: root + "/gone.txt")) == nil)
        #expect(system.launches.count == 1)
    }

    /// A port takes no file but as it starts: one running is started again
    /// with it.
    @Test func aRunningPortIsStartedAgainWithTheFile() throws {
        let root = NSTemporaryDirectory() + "oto-port-\(getpid())-\(UInt32.random(in: 0..<UInt32.max))"
        try FileManager.default.createDirectory(atPath: root, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(atPath: root) }
        try Data().write(to: URL(fileURLWithPath: root + "/a.txt"))
        let system = FakeSystem()
        system.known[100] = LaunchWire.Application(identifier: "words", name: "Words", path: "/A/words.desktop")
        system.handlers = ["txt": 100]
        let (workspace, _) = make(system)
        #expect(workspace.open(URL(fileURLWithPath: root + "/a.txt")))
        #expect(workspace.open(URL(fileURLWithPath: root + "/a.txt")))
        #expect(system.launches.count == 2 && system.pauses == 0)
    }

    /// Two documents asked for while their application is being started both
    /// reach it.
    @Test func aSecondDocumentAskedForWhileStartingIsNotDropped() throws {
        let system = FakeSystem()
        system.knows(100, "edit")
        let (workspace, center) = make(system)
        system.takesFiles = [900]
        system.duringLaunch = {
            center.open(path: "/Applications/edit.app", files: ["/two"], another: false) { _ in }
        }
        let first = Opened()
        center.open(path: "/Applications/edit.app", files: ["/one"], another: false) { result in
            first.application = try? result.get()
        }
        _ = workspace
        #expect(first.application != nil && system.launches.count == 1)
        #expect(system.launchedWith == [["/one"]] && system.delivered == ["900 /two"])
    }

    private func opening(_ body: (@escaping @Sendable (NSRunningApplication?, (any Error)?) -> Void) -> Void) -> Opened {
        let result = Opened()
        body {
            result.application = $0
            result.error = $1
        }
        return result
    }

    /// What `open(_:)` answers before the application has, the completion
    /// handler says after: an application that refuses loses the file
    /// aloud, and isn't asked again.
    @Test func theCompletionHandlerSaysWhetherTheApplicationTookTheFile() throws {
        let root = NSTemporaryDirectory() + "oto-done-\(getpid())-\(UInt32.random(in: 0..<UInt32.max))"
        try FileManager.default.createDirectory(atPath: root + "/Folder", withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(atPath: root) }
        try Data().write(to: URL(fileURLWithPath: root + "/a.txt"))
        let file = URL(fileURLWithPath: root + "/a.txt")
        let system = FakeSystem()
        system.knows(100, "edit")
        system.knows(300, "com.otorongo.finder")
        system.handlers = ["txt": 100]
        system.first = [listed(1, 100)]
        system.takesFiles = [100]
        let (workspace, _) = make(system)
        let configuration = NSWorkspace.OpenConfiguration()
        // Taken.
        var done = opening { workspace.open(file, configuration: configuration, completionHandler: $0) }
        #expect(done.application?.bundleIdentifier == "edit" && done.error == nil
                && system.delivered == ["100 \(root)/a.txt"])
        // Refused: said so, with its reason, and not asked again or started again.
        system.refusals = [100: "no way"]
        system.delivered = []
        system.pauses = 0
        done = opening { workspace.open(file, configuration: configuration, completionHandler: $0) }
        #expect(done.application == nil && done.error?.localizedDescription.contains("no way") == true)
        #expect(system.pauses == 0 && system.launches.isEmpty && system.delivered.isEmpty)
        // `open(_:)` still answers before.
        #expect(workspace.open(file))
        // Several files, to the application named.
        system.refusals = [:]
        system.delivered = []
        try Data().write(to: URL(fileURLWithPath: root + "/b.txt"))
        done = opening {
            workspace.open([file, URL(fileURLWithPath: root + "/b.txt")],
                           withApplicationAt: URL(fileURLWithPath: "/Applications/edit.app"),
                           configuration: configuration, completionHandler: $0)
        }
        #expect(done.application != nil && system.delivered == ["100 \(root)/a.txt", "100 \(root)/b.txt"])
        // What can't be handed over is named, and nothing is asked.
        system.delivered = []
        done = opening {
            workspace.open([file, URL(string: "https://example.org/")!],
                           withApplicationAt: URL(fileURLWithPath: "/Applications/edit.app"),
                           configuration: configuration, completionHandler: $0)
        }
        #expect(done.error != nil && system.delivered.isEmpty)
        done = opening { workspace.open(URL(fileURLWithPath: root + "/gone.txt"), configuration: configuration, completionHandler: $0) }
        #expect(done.error != nil)
        done = opening { workspace.open(URL(string: "https://example.org/")!, configuration: configuration, completionHandler: $0) }
        #expect(done.error != nil)
        #expect(mkfifo(root + "/pipe.txt", 0o600) == 0)
        done = opening { workspace.open(URL(fileURLWithPath: root + "/pipe.txt"), configuration: configuration, completionHandler: $0) }
        #expect(done.error != nil)
        // A folder is the Finder's to say.
        let folder = URL(fileURLWithPath: root + "/Folder")
        done = opening { workspace.open(folder, configuration: configuration, completionHandler: $0) }
        #expect(system.shownByWaiting == [root + "/Folder"] && done.error == nil)
        // The application is the Finder that took it, so that the `async`
        // form, whose application isn't optional, has one.
        #expect(done.application?.bundleIdentifier == "com.otorongo.finder" && done.application?.processIdentifier == 700)
        // Arguments and environment go to a new instance (the pages), which
        // `lsd` can't give them: asking to start one says so, not dropping
        // them. An application already running, not asked to be started
        // again, is only told of the files, and they are ignored.
        let configured = NSWorkspace.OpenConfiguration()
        configured.arguments = ["-x"]
        done = opening { workspace.open(file, configuration: configured, completionHandler: $0) }
        #expect(done.error == nil && done.application != nil, "edit runs: told of the file")
        let another = NSWorkspace.OpenConfiguration()
        another.environment = ["A": "b"]
        another.createsNewApplicationInstance = true
        let launches = system.launches.count
        done = opening {
            workspace.openApplication(at: URL(fileURLWithPath: "/Applications/edit.app"),
                                      configuration: another, completionHandler: $0)
        }
        #expect(done.error != nil && system.launches.count == launches)
        // Not running, so it would be started: refused too.
        system.knows(400, "idle")
        done = opening {
            workspace.openApplication(at: URL(fileURLWithPath: "/Applications/idle.app"),
                                      configuration: configured, completionHandler: $0)
        }
        #expect(done.error != nil && system.launches.count == launches)
        system.finderAnswer = .failed("busy")
        done = opening { workspace.open(folder, configuration: configuration, completionHandler: $0) }
        #expect(done.error?.localizedDescription.contains("busy") == true)
        system.finderAnswer = .noService
        done = opening { workspace.open(folder, configuration: configuration, completionHandler: $0) }
        #expect(done.error != nil)
    }

    /// A bundle whose service isn't up is waited for; one that refuses
    /// isn't.
    @Test func aRefusalIsNotWaitedOutAndANoServiceIs() {
        let system = FakeSystem()
        system.knows(100, "edit")
        system.first = [listed(1, 100)]
        let (workspace, center) = make(system)
        _ = workspace
        system.duringPause = { system.takesFiles = [100] }
        let waited = Opened()
        center.open(path: "/Applications/edit.app", files: ["/x"], another: false) { result in
            waited.application = try? result.get()
        }
        #expect(waited.application != nil && system.pauses == 1)
        system.refusals = [100: "no"]
        system.pauses = 0
        let refused = Opened()
        center.open(path: "/Applications/edit.app", files: ["/x"], another: false) { result in
            if case .failure(let error) = result { refused.error = error }
        }
        #expect(refused.error != nil && system.pauses == 0)
    }

    /// One that has gone between being listed and being asked said nothing: it
    /// is started again, as before, and not reported as refusing.
    @Test func anApplicationThatJustQuitIsStartedAgain() {
        let system = FakeSystem()
        system.knows(100, "edit")
        system.first = [listed(1, 100)]
        system.refusals = [100: "no connection"]
        system.gone = [100]
        let (workspace, center) = make(system)
        _ = workspace
        let again = Opened()
        center.open(path: "/Applications/edit.app", files: ["/x"], another: false) { result in
            again.application = try? result.get()
        }
        #expect(again.application != nil && system.launches.count == 1 && system.launchedWith == [["/x"]])
    }

    /// The `async` forms say what the handlers do.
    @Test func theAsyncFormsSayWhatTheHandlersDo() async throws {
        let root = NSTemporaryDirectory() + "oto-async-\(getpid())-\(UInt32.random(in: 0..<UInt32.max))"
        try FileManager.default.createDirectory(atPath: root, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(atPath: root) }
        try Data().write(to: URL(fileURLWithPath: root + "/a.txt"))
        let file = URL(fileURLWithPath: root + "/a.txt")
        let system = FakeSystem()
        system.knows(100, "edit")
        system.handlers = ["txt": 100]
        system.first = [listed(1, 100)]
        system.takesFiles = [100]
        let (workspace, _) = make(system)
        // Started here, on the thread the fake is for: the calls below may not be.
        _ = workspace.runningApplications
        let configuration = NSWorkspace.OpenConfiguration()
        let app = try await workspace.open(file, configuration: configuration)
        #expect(app.bundleIdentifier == "edit" && system.delivered == ["100 \(root)/a.txt"])
        let named = try await workspace.open([file], withApplicationAt: URL(fileURLWithPath: "/Applications/edit.app"),
                                             configuration: configuration)
        #expect(named.bundleIdentifier == "edit")
        system.refusals = [100: "no"]
        var failures = 0
        do { _ = try await workspace.open(file, configuration: configuration) } catch { failures += 1 }
        do {
            _ = try await workspace.open([URL(string: "https://example.org/")!],
                                         withApplicationAt: URL(fileURLWithPath: "/Applications/edit.app"),
                                         configuration: configuration)
        } catch { failures += 1 }
        #expect(failures == 2)
    }

    @Test func theOpenConfigurationHasApplesMembersAndCopies() {
        let c = NSWorkspace.OpenConfiguration()
        #expect(c.activates && !c.createsNewApplicationInstance && c.addsToRecentItems && !c.hides && !c.hidesOthers
                && c.promptsUserIfNeeded && c.allowsRunningApplicationSubstitution && !c.requiresUniversalLinks
                && !c.isForPrinting && c.arguments.isEmpty && c.environment.isEmpty)
        c.hides = true
        c.arguments = ["-x"]
        c.environment = ["A": "b"]
        c.createsNewApplicationInstance = true
        let copy = c.copy() as? NSWorkspace.OpenConfiguration
        #expect(copy !== c && copy?.hides == true && copy?.arguments == ["-x"] && copy?.environment == ["A": "b"]
                && copy?.createsNewApplicationInstance == true)
        copy?.arguments = []
        #expect(c.arguments == ["-x"])
    }

    @Test func whatIsAtAPathIsAskedOncePerQuestion() throws {
        let root = NSTemporaryDirectory() + "oto-once-\(getpid())-\(UInt32.random(in: 0..<UInt32.max))"
        try FileManager.default.createDirectory(atPath: root + "/Some.app", withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(atPath: root) }
        let workspace = NSWorkspace.shared
        let before = NSWorkspace._kindLookups
        #expect(workspace.isFilePackage(atPath: root + "/Some.app"))
        #expect(NSWorkspace._kindLookups == before + 1)
        _ = workspace.icon(forFile: root + "/Some.app")
        #expect(NSWorkspace._kindLookups == before + 2)
    }

    @Test func whatIsNotAnApplicationIsNotOpened() {
        let system = FakeSystem()
        let (workspace, _) = make(system)
        let nothing = open(workspace, "/nowhere.app")
        #expect(nothing.application == nil && nothing.error != nil && system.launches.isEmpty)
        #expect(!workspace.open(URL(fileURLWithPath: "/nowhere.app")))
        #expect(!workspace.open(URL(string: "https://example.org/x.app")!))
    }
}
