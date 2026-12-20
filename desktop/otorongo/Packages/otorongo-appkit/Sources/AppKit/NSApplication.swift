import CoreFoundation
// SPDX-License-Identifier: BSD-2-Clause
//
// NSApplication: the shared application, its run loop, event dispatch and
// the search for an action's target (PHASE3 P3.3, FRAMEWORKS §2.7).
//
// One run loop serves everything (spike A): window backends and service
// sockets are DispatchSources on the main queue, which the run loop drains.
// Events are queued by `postEvent(_:atStart:)` and dispatched in order on
// the next turn of the loop, as Cocoa does.

@_spi(Otorongo) internal import OtoIPC
@_spi(Otorongo) internal import OtoUndo
#if canImport(Glibc)
import Glibc
#endif

/// The app's delegate. Natively the methods have default implementations
/// instead of being optional (under Objective-C interop they will be
/// `@objc optional`).
@MainActor
public protocol NSApplicationDelegate: AnyObject {
    func applicationWillFinishLaunching(_ notification: Notification)
    func applicationDidFinishLaunching(_ notification: Notification)
    func applicationShouldTerminate(_ sender: NSApplication) -> NSApplication.TerminateReply
    func applicationWillTerminate(_ notification: Notification)
    func applicationShouldTerminateAfterLastWindowClosed(_ sender: NSApplication) -> Bool
    func applicationWillHide(_ notification: Notification)
    func applicationDidHide(_ notification: Notification)
    func applicationWillUnhide(_ notification: Notification)
    func applicationDidUnhide(_ notification: Notification)
    func applicationWillBecomeActive(_ notification: Notification)
    func applicationDidBecomeActive(_ notification: Notification)
    func applicationWillResignActive(_ notification: Notification)
    func applicationDidResignActive(_ notification: Notification)
    func applicationShouldHandleReopen(_ sender: NSApplication, hasVisibleWindows flag: Bool) -> Bool
    func applicationShouldOpenUntitledFile(_ sender: NSApplication) -> Bool
    func applicationOpenUntitledFile(_ sender: NSApplication) -> Bool
    /// URLs the application is asked to open. Apple's page: with this
    /// implemented, `application(_:openFile:)` and `application(_:openFiles:)`
    /// aren't called. The default hands the files among them to
    /// `application(_:openFiles:)`.
    func application(_ application: NSApplication, open urls: [URL])
    /// The file to open: true if it was opened. Called, before
    /// `applicationDidFinishLaunching(_:)` if it started the application,
    /// by the default `application(_:openFiles:)`.
    func application(_ sender: NSApplication, openFile filename: String) -> Bool
    /// The files to open. The default calls `application(_:openFile:)` for
    /// each and replies success if all were opened, else failure. An
    /// implementation of one's own replies itself, with
    /// `NSApplication.reply(toOpenOrPrint:)`; one that doesn't reply is taken
    /// to have opened them.
    func application(_ sender: NSApplication, openFiles filenames: [String])
    /// The items the application adds to its Dock tile's menu: shown below
    /// its windows and above the Dock's own (Keep In Dock, Show In Finder,
    /// Quit), as in the 2002 HIG's Figure 3-2, when the person
    /// presses the tile with the other button or holds it. Called each time
    /// the menu is asked for. Choosing an item sends its action, as a click in
    /// any menu does. Nil, or an empty menu, adds nothing. Items need an
    /// action; targets are looked for as in other menus.
    func applicationDockMenu(_ sender: NSApplication) -> NSMenu?
}

extension NSApplicationDelegate {
    public func applicationWillFinishLaunching(_ notification: Notification) {}
    public func applicationDidFinishLaunching(_ notification: Notification) {}
    public func applicationShouldTerminate(_ sender: NSApplication) -> NSApplication.TerminateReply { .terminateNow }
    public func applicationWillTerminate(_ notification: Notification) {}
    public func applicationShouldTerminateAfterLastWindowClosed(_ sender: NSApplication) -> Bool { false }
    public func applicationWillHide(_ notification: Notification) {}
    public func applicationDidHide(_ notification: Notification) {}
    public func applicationWillUnhide(_ notification: Notification) {}
    public func applicationDidUnhide(_ notification: Notification) {}
    public func applicationWillBecomeActive(_ notification: Notification) {}
    public func applicationDidBecomeActive(_ notification: Notification) {}
    public func applicationWillResignActive(_ notification: Notification) {}
    public func applicationDidResignActive(_ notification: Notification) {}
    public func applicationShouldHandleReopen(_ sender: NSApplication, hasVisibleWindows flag: Bool) -> Bool { true }
    public func applicationShouldOpenUntitledFile(_ sender: NSApplication) -> Bool { true }
    public func applicationOpenUntitledFile(_ sender: NSApplication) -> Bool { false }
    public func application(_ application: NSApplication, open urls: [URL]) {
        let files = urls.filter(\.isFileURL).map(\.path)
        if files.isEmpty {
            if !urls.isEmpty { application.reply(toOpenOrPrint: .failure) }
            return
        }
        self.application(application, openFiles: files)
    }
    public func applicationDockMenu(_ sender: NSApplication) -> NSMenu? { nil }
    public func application(_ sender: NSApplication, openFile filename: String) -> Bool { false }
    public func application(_ sender: NSApplication, openFiles filenames: [String]) {
        var all = true
        for file in filenames where !application(sender, openFile: file) { all = false }
        sender.reply(toOpenOrPrint: all ? .success : .failure)
    }
}

/// Run `body` at the next turn of the run loop of the thread that runs
/// main-actor code.
///
/// That thread's loop is `RunLoop.current` here, not `RunLoop.main`: in an
/// app's top-level code they are the same, but once `dispatchMain()` has run
/// (an async main, swift-testing) the main queue, and so the main actor, is
/// served on another thread, `RunLoop.main` cannot be run from it, and its
/// timers never fire (checked on swift-corelibs-foundation). A zero-delay
/// timer, not a main-queue block, because code that is itself a main-queue
/// block and runs the loop would never see queued main-queue work; and not a
/// run-loop block, which does not wake a sleeping loop.
func _onNextLoopTurn(_ body: @escaping @MainActor () -> Void) {
    nonisolated(unsafe) let b = body
    RunLoop.current.add(Timer(timeInterval: 0, repeats: false) { _ in MainActor.assumeIsolated { unsafe b() } }, forMode: .common)
}

/// The shared application (Cocoa's global `NSApp`).
@MainActor public var NSApp: NSApplication! { NSApplication.shared }

#if OTO_OBJC
@objc(NSApplication) @objcMembers
#endif
@Responder
@MainActor
open class NSApplication: NSResponder {
    public static let willFinishLaunchingNotification = Notification.Name("NSApplicationWillFinishLaunchingNotification")
    public static let didFinishLaunchingNotification = Notification.Name("NSApplicationDidFinishLaunchingNotification")
    public static let willTerminateNotification = Notification.Name("NSApplicationWillTerminateNotification")
    public static let willHideNotification = Notification.Name("NSApplicationWillHideNotification")
    public static let didHideNotification = Notification.Name("NSApplicationDidHideNotification")
    public static let willUnhideNotification = Notification.Name("NSApplicationWillUnhideNotification")
    public static let didUnhideNotification = Notification.Name("NSApplicationDidUnhideNotification")
    public static let willBecomeActiveNotification = Notification.Name("NSApplicationWillBecomeActiveNotification")
    public static let didBecomeActiveNotification = Notification.Name("NSApplicationDidBecomeActiveNotification")
    public static let willResignActiveNotification = Notification.Name("NSApplicationWillResignActiveNotification")
    public static let didResignActiveNotification = Notification.Name("NSApplicationDidResignActiveNotification")

    private static var _shared: NSApplication?
    /// The thread the shared application was made on, for what isn't
    /// isolated to the main actor (NSWorkspace). Set once, with `_shared`;
    /// read from any thread, so under a lock, which also orders what the
    /// thread's own state was set to before it can be seen.
    nonisolated static var _home: ServingThread? {
        get { homeLock.withLock { unsafe homeStorage } }
        set { homeLock.withLock { unsafe homeStorage = newValue } }
    }
    nonisolated private static let homeLock = NSLock()
    nonisolated(unsafe) private static var homeStorage: ServingThread?

    /// The shared application, made on first use.
    public class var shared: NSApplication {
        if let a = _shared { return a }
        // First of all, before anything is started from here.
        let count = Self._takeLaunchFileCount()
        let a = NSApplication()
        a._launchFileCount = count
        _shared = a
        _home = ServingThread()
        // Where distributed notifications are delivered.
        DistributedNotificationCenter._deliverOnThisThread()
        return a
    }

    public weak var delegate: (any NSApplicationDelegate)?

    /// The menus: shown by the menu bar (Phase 4), published over MenuWire
    /// (MenuExport.swift), and searched for key equivalents. Where no bar
    /// shows them, document windows show them in a strip (MenuStrip.swift).
    open var mainMenu: NSMenu? {
        didSet {
            if mainMenu != nil { _publishService() }
            _menuExport?.menusChanged()
            _menuStripsChanged()
        }
    }

    /// Have every window's menu strip come, go or read the menus again.
    func _menuStripsChanged() {
        for w in windows { w._updateMenuStrip() }
    }

    var _menuExport: MenuExport?
    lazy var _services = ServicesState()

    /// Offer the application's service, once, and tell the system where.
    func _publishService() {
        if _menuExport == nil { _menuExport = MenuExport(app: self) }
        _menuExport?.publish()
        let address = _menuExport?.address ?? ""
        _backend._setApplicationMenuAddress(address)
        for w in windows { w._backend?.setMenuAddress(address) }
    }

    /// What the delegate said, with `reply(toOpenOrPrint:)`, of the files
    /// it is being asked to open.
    private var _openReply: DelegateReply?

    /// Tell the application how opening files went (Apple's page: "handles
    /// errors that might occur when the user attempts to open or print
    /// files"). Delegates call it from `application(_:openFiles:)`; the
    /// default one does it for them. Nothing is done with it beyond what the
    /// request is answered: the requester hears a failure or a cancel as a
    /// refusal. Not here: printing, and an alert for a failure.
    open func reply(toOpenOrPrint reply: DelegateReply) { _openReply = reply }

    /// The app was asked to open files: it hears, and comes forward. What
    /// it says of them is the answer: a refusal when it has no delegate, or
    /// the delegate replied a failure or a cancel; one that never replies
    /// has taken them.
    @discardableResult
    func _open(_ urls: [URL]) -> CommandResult {
        guard !urls.isEmpty else { return .refused("nothing was given to open") }
        guard let delegate else { return .refused("this application opens no files") }
        _openReply = nil
        delegate.application(self, open: urls)
        let reply = _openReply
        _openReply = nil
        switch reply {
        case .failure?: return .refused("the application couldn\u{2019}t open them")
        case .cancel?: return .refused("opening them was cancelled")
        default:
            activate()
            return .ok(nil)
        }
    }

    /// The files a program in a bundle was started with: `lsd` starts it with
    /// exactly its own path and the files, and says how many files in its
    /// environment (`LaunchWire.openFilesVariable`), which is where Apple's
    /// launch passes the files of an open request and no other argument. So
    /// the count must be all the arguments after the program's name: a count
    /// that leaves some over is one inherited from elsewhere, for arguments
    /// that are not the request's (an option's value, say). Only whole paths
    /// to what is there. No count, no files: a program started by hand takes
    /// none of its arguments for any.
    static func _launchFiles(_ arguments: [String], isBundle: Bool, count: Int?) -> [URL] {
        guard isBundle, let count, count > 0, count == arguments.count - 1 else { return [] }
        return arguments.dropFirst().filter { $0.hasPrefix("/") && FileManager.default.fileExists(atPath: $0) }
            .map { URL(fileURLWithPath: $0) }
    }

    /// The count `lsd` set, which is read and taken out of the environment
    /// when the application is made, so that nothing this program starts
    /// inherits it. `read` and `remove` are the environment's, which a test
    /// gives its own.
    static func _takeLaunchFileCount(
        read: (String) -> String? = { unsafe getenv($0).map { unsafe String(cString: $0) } },
        remove: (String) -> Void = { unsafe unsetenv($0) }) -> Int? {
        let name = LaunchWire.openFilesVariable
        let value = read(name)
        remove(name)
        return value.flatMap { Int($0) }
    }

    /// What the program was started with, and how many of its last arguments
    /// the open request that started it named, taken when it was made.
    var _launchArguments = CommandLine.arguments
    var _launchFileCount: Int?
    var _launchIsBundle = Bundle.main.bundlePath.hasSuffix(".app")

    /// The app was opened again (a click on its Dock tile): it is shown if
    /// hidden, and comes forward. Unless the delegate says it has seen to
    /// it: a minimised window comes back when none is on screen (the last
    /// one minimised), and with no window at all the delegate is asked for an
    /// untitled one. Aqua Human Interface Guidelines (2002), "Clicking in
    /// the Dock": "If there are no unminimized windows when the user clicks
    /// the Dock icon, the last minimized window should be expanded and made
    /// active. If no documents are open, the application should open a new
    /// window."
    func _reopen() {
        if isHidden { unhide(nil) }
        // Only the application's own windows count: not panels, and not a
        // surface placed in a shell layer (the Finder's desktop, which is
        // always on screen, would otherwise stand for a window forever).
        let real = windows.filter { !($0 is NSPanel) && $0._layerPlacement == nil }
        let onScreen = real.contains { $0.isVisible && !$0.isMiniaturized }
        // A minimised window counts as visible (Apple's page).
        let visible = onScreen || real.contains(where: \.isMiniaturized)
        if delegate?.applicationShouldHandleReopen(self, hasVisibleWindows: visible) ?? true, !onScreen {
            if let minimised = real.filter(\.isMiniaturized).max(by: { $0._miniaturizedAt < $1._miniaturizedAt }) {
                minimised.deminiaturize(nil)
            } else if delegate?.applicationShouldOpenUntitledFile(self) ?? true {
                _ = delegate?.applicationOpenUntitledFile(self)
            }
        }
        activate()
    }

    /// Where this application's menus are published (`menus.<bundle id>.<pid>`),
    /// once a main menu is set; windows tell the WindowServer.
    @_spi(Otorongo) public var _menuAddress: String? { _menuExport?.address }

    /// A menu changed; if it is the main menu (or under it), tell MenuWire.
    func _menuChanged(_ root: NSMenu) {
        guard root === mainMenu else { return }
        _menuExport?.menusChanged()
        _menuStripsChanged()
    }
    public private(set) var isRunning = false
    public var windows: [NSWindow] { windowList.compactMap(\.window) }
    private var windowList: [WindowEntry] = []

    /// A window that is ordered in, or was and hasn't closed, is held here.
    /// One never shown, or closed, is only listed while something else holds
    /// it: nobody can reach one that nothing holds, and it goes. (On the Mac
    /// one that is released when closed is deallocated; here that means the
    /// app lets go of it, and whoever still holds it can show it again.)
    private struct WindowEntry {
        var held: NSWindow?
        weak var kept: NSWindow?
        var window: NSWindow? { held ?? kept }
    }
    public private(set) var keyWindow: NSWindow?
    public private(set) var mainWindow: NSWindow?

    /// See `_waitInPoll`.
    var _lastWaitWasReady = false
    /// Backends beside the application's own (`_addBackend`).
    private var _addedBackends: [any WindowBackendProvider] = []
    /// Another backend some windows are on: its input is waited for too.
    @_spi(Otorongo) public func _addBackend(_ backend: any WindowBackendProvider) {
        _addedBackends.append(backend)
    }

    /// What a wait should wake for.
    var _waitDescriptors: [Int32] {
        (_backendStorage?._waitDescriptors ?? []) + _addedBackends.flatMap(\._waitDescriptors)
    }
    /// Have what came on them read now.
    func _readWindowInput() {
        _backendStorage?._readInput()
        for backend in _addedBackends { backend._readInput() }
    }

    private var queue: [NSEvent] = []
    private var drainScheduled = false
    private var nextWindowNumber = 1
    var launched = false
    var _hasLaunched: Bool { launched }

    public override init() { super.init() }

    // MARK: Backend (SPI)

    /// Where windows are shown, chosen on first use: Wayland when a
    /// compositor answers (`$WAYLAND_DISPLAY`), else offscreen.
    /// `OTO_APPKIT_BACKEND=offscreen` or `=wayland` forces the choice (a
    /// forced Wayland with no compositor stops the app). Tests set their own.
    @_spi(Otorongo) public var _backend: any WindowBackendProvider {
        get {
            if let b = _backendStorage { return b }
            let b = Self._automaticBackend()
            _backendStorage = b
            return b
        }
        set { _backendStorage = newValue }
    }
    private var _backendStorage: (any WindowBackendProvider)?

    static func _automaticBackend() -> any WindowBackendProvider {
        let want = ProcessInfo.processInfo.environment["OTO_APPKIT_BACKEND"] ?? ""
        if want == "offscreen" { return OffscreenBackendProvider() }
        if let w = WaylandBackendProvider() {
            // The compositor going away ends the application, as an X client ends when its server does: with the
            // connection gone nothing can be shown, and a process left behind keeps the session's descriptors open
            // (found by the smokes of D4, which left the sample application running after the session ended).
            w.display.onDisconnect = {
                FileHandle.standardError.write(Data("AppKit: the compositor closed the connection\n".utf8))
                exit(0)
            }
            return w
        }
        if want == "wayland" {
            FileHandle.standardError.write(Data("AppKit: no Wayland compositor answered (OTO_APPKIT_BACKEND=wayland)\n".utf8))
            exit(1)
        }
        return OffscreenBackendProvider()
    }

    /// What `terminate(_:)` finally does; tests replace it so the process
    /// survives (Cocoa calls `exit`).
    @_spi(Otorongo) public var _exit: (Int32) -> Void = { code in exit(code) }

    func _beep() { _backend.beep() }

    // MARK: Windows

    func _register(_ w: NSWindow) -> Int {
        windowList.removeAll { $0.window == nil }
        windowList.append(WindowEntry(kept: w))
        defer { nextWindowNumber += 1 }
        return nextWindowNumber
    }

    /// Hold `w` while it is open; once it is closed, only list it. One
    /// that left the list (released when closed) and is shown again comes
    /// back to it.
    func _setHeld(_ w: NSWindow, _ held: Bool) {
        let entry = WindowEntry(held: held ? w : nil, kept: held ? nil : w)
        if let i = windowList.firstIndex(where: { $0.window === w }) {
            windowList[i] = entry
        } else if held {
            windowList.append(entry)
        }
    }

    func _unregister(_ w: NSWindow) {
        windowList.removeAll { $0.window === w || $0.window == nil }
        if keyWindow === w { keyWindow = nil }
        if mainWindow === w { mainWindow = nil }
    }

    func _setKey(_ w: NSWindow?) { keyWindow = w }
    func _setMain(_ w: NSWindow?) { mainWindow = w }

    public func window(withWindowNumber number: Int) -> NSWindow? {
        windows.first { $0.windowNumber == number }
    }

    // MARK: Running

    /// Send the launching notifications once (Cocoa does this at the start
    /// of `run`).
    open func finishLaunching() {
        guard !launched else { return }
        launched = true
        _followColorVariant()
        let will = Notification(name: Self.willFinishLaunchingNotification, object: self)
        delegate?.applicationWillFinishLaunching(will)
        NotificationCenter.default.post(will)
        _publishService()
        // Launched with files to open, it opens them; with none, an untitled
        // one, if the delegate makes one. (Before "did finish launching":
        // unverified.)
        let files = Self._launchFiles(_launchArguments, isBundle: _launchIsBundle, count: _launchFileCount)
        if !files.isEmpty {
            _openReply = nil
            delegate?.application(self, open: files)
            _openReply = nil
        } else if delegate?.applicationShouldOpenUntitledFile(self) ?? true {
            _ = delegate?.applicationOpenUntitledFile(self)
        }
        let did = Notification(name: Self.didFinishLaunchingNotification, object: self)
        delegate?.applicationDidFinishLaunching(did)
        NotificationCenter.default.post(did)
    }

    /// Run the main loop until `stop(_:)` or `terminate(_:)`.
    open func run() {
        finishLaunching()
        isRunning = true
        // A timer far in the future keeps the run loop waiting rather than
        // returning at once when nothing else is scheduled. Work arrives as
        // main-queue blocks (backends' DispatchSources) or zero-delay timers
        // (`_onNextLoopTurn`); either makes `run(mode:before:)` return, and
        // `isRunning` is checked each time. Where AppKit does its own
        // waiting (`RunLoopWait.swift`) it isn't needed.
        let keepAlive = Timer(timeInterval: 1e9, repeats: false) { _ in }
        RunLoop.current.add(keepAlive, forMode: .default)
        runs += 1
        defer {
            keepAlive.invalidate()
            waking?.invalidate()
            waking = nil
            runs -= 1
        }
        while isRunning {
            _turnLoop(before: .distantFuture)
        }
    }

    /// Stop the main loop after the current event. Called from outside an
    /// event, it wakes the loop so the stop takes effect.
    @IBAction open func stop(_ sender: Any?) {
        // From within a modal loop it ends that loop, not the main one
        // (Apple's page for `stop(_:)`).
        if !_modalRuns.isEmpty { return stopModal() }
        isRunning = false
        guard runs > 0 else { return _onNextLoopTurn {} }
        guard waking == nil else { return }
        // A timer firing doesn't end Foundation's wait, and one fired
        // before the wait begins leaves it waiting for ever. So this one
        // stops whatever wait it fires in, again and again until `run` has
        // returned: a stopped wait may be one nested in `run`'s.
        let timer = Timer(fire: Date(), interval: 0.01, repeats: true) { _ in
            CFRunLoopStop(CFRunLoopGetCurrent())
        }
        RunLoop.current.add(timer, forMode: .common)
        waking = timer
    }

    /// The modal loops under way, the innermost last (NSModal.swift).
    var _modalRuns: [_ModalRun] = []

    /// `run()`s under way, and the timer waking the one being stopped.
    private var runs = 0
    private var waking: Timer?

    /// Ask the delegate, then end the app.
    @IBAction open func terminate(_ sender: Any?) {
        let reply = delegate?.applicationShouldTerminate(self) ?? .terminateNow
        guard reply == .terminateNow else { return }
        let n = Notification(name: Self.willTerminateNotification, object: self)
        delegate?.applicationWillTerminate(n)
        NotificationCenter.default.post(n)
        // What was copied here is to be there after.
        NSPasteboard.general._handOver()
        isRunning = false
        _exit(0)
    }

    // MARK: Being active (10.0)

    /// Whether this is the application in front. It need not have a window.
    public private(set) var isActive = false

    /// Ask to come to the front. As on the Mac since 14, asking doesn't
    /// make it so: an application behind can't put itself in front of
    /// another unless the person's input, or the one in front, lets it.
    open func activate() {
        if let window = keyWindow ?? mainWindow ?? windows.first(where: { $0.isVisible && $0.canBecomeKey }) {
            window._backend?.activate()
        } else {
            _backend._requestActivation()
        }
    }

    /// The older call. `ignoreOtherApps` can't be kept: the system decides.
    open func activate(ignoringOtherApps ignoreOtherApps: Bool) {
        activate()
    }

    /// The system says whether the app is in front.
    @_spi(Otorongo) public func _systemActivatedApplication(_ active: Bool) {
        guard active != isActive else { return }
        post(active ? Self.willBecomeActiveNotification : Self.willResignActiveNotification) {
            if active { $0.applicationWillBecomeActive($1) } else { $0.applicationWillResignActive($1) }
        }
        isActive = active
        // The strips are drawn dimmed behind, and a menu open from one goes.
        for w in windows {
            guard let strip = w._menuStrip else { continue }
            if !active { strip.close() }
            strip.needsDisplay = true
        }
        post(active ? Self.didBecomeActiveNotification : Self.didResignActiveNotification) {
            if active { $0.applicationDidBecomeActive($1) } else { $0.applicationDidResignActive($1) }
        }
    }

    /// Where the system doesn't say, a window of ours being the active one
    /// does. `window` has just been activated or deactivated.
    func _windowActivationChanged(_ window: NSWindow, _ active: Bool) {
        guard !_backend._reportsApplicationActive else { return }
        // Another of ours may have been activated first.
        if !active, windows.contains(where: { $0 !== window && $0.isKeyWindow }) { return }
        _systemActivatedApplication(active)
    }

    // MARK: Hiding (10.0)

    /// Whether the app is hidden: by `hide(_:)`, or by the menu bar or the
    /// Dock where the system tells AppKit (`otorongo-application-v1`).
    public private(set) var isHidden = false
    /// Whether the system is keeping the windows off the screen. They stay
    /// ordered in, so they come back as they were, but none is visible.
    private(set) var _concealsWindows = false
    /// The windows AppKit took down itself, on a system that can't hide.
    private var hiddenWindows: [NSWindow] = []
    /// Requests the system has yet to answer. Until the last answer is in,
    /// an earlier one doesn't undo what was asked since.
    private var hideAnswersDue = 0

    /// Hide the app, as ⌘H does. The system is asked to; where it can't, the
    /// windows are ordered out and remembered.
    @IBAction open func hide(_ sender: Any?) {
        guard !isHidden else { return }
        post(Self.willHideNotification) { $0.applicationWillHide($1) }
        if _backend.setApplicationHidden(true, activate: false) {
            hideAnswersDue += 1
            _concealsWindows = true
        } else {
            hiddenWindows = windows.filter(\.isVisible)
            for w in hiddenWindows { w.orderOut(nil) }
        }
        isHidden = true
        post(Self.didHideNotification) { $0.applicationDidHide($1) }
    }

    /// Hide every other app (⌥⌘H). The system does it only for the app in
    /// front.
    @IBAction open func hideOtherApplications(_ sender: Any?) {
        _backend._hideOtherApplications()
    }

    /// Show every hidden app, this one too.
    @IBAction open func unhideAllApplications(_ sender: Any?) {
        unhideWithoutActivation()
        _backend._unhideAllApplications()
    }

    /// Show the app again, in front.
    @IBAction open func unhide(_ sender: Any?) {
        unhide(activate: true)
    }

    /// Show the app again without bringing it forward. Where the system
    /// can't hide, the windows are mapped anew, and a compositor may focus
    /// them whatever AppKit asks.
    open func unhideWithoutActivation() {
        unhide(activate: false)
    }

    private func unhide(activate: Bool) {
        guard isHidden else { return }
        post(Self.willUnhideNotification) { $0.applicationWillUnhide($1) }
        let back = hiddenWindows
        hiddenWindows = []
        if _backend.setApplicationHidden(false, activate: activate) {
            hideAnswersDue += 1
            _concealsWindows = false
        }
        isHidden = false
        for w in back { w.orderFront(nil) }
        if activate { back.last?.makeKeyAndOrderFront(nil) }
        post(Self.didUnhideNotification) { $0.applicationDidUnhide($1) }
    }

    /// The system says whether the app is hidden: an answer to a request, or
    /// something done from outside. The notifications for the latter come
    /// after the fact, the "will" ones too.
    @_spi(Otorongo) public func _systemHidApplication(_ hidden: Bool) {
        if hideAnswersDue > 0 { hideAnswersDue -= 1 }
        guard hideAnswersDue == 0, hidden != isHidden else { return }
        post(hidden ? Self.willHideNotification : Self.willUnhideNotification) {
            if hidden { $0.applicationWillHide($1) } else { $0.applicationWillUnhide($1) }
        }
        isHidden = hidden
        _concealsWindows = hidden
        post(hidden ? Self.didHideNotification : Self.didUnhideNotification) {
            if hidden { $0.applicationDidHide($1) } else { $0.applicationDidUnhide($1) }
        }
    }

    private func post(_ name: Notification.Name, _ tell: (any NSApplicationDelegate, Notification) -> Void) {
        let n = Notification(name: name, object: self)
        if let delegate { tell(delegate, n) }
        NotificationCenter.default.post(n)
    }

    // MARK: The standard About panel (10.0)

    private var aboutPanel: NSPanel?
    /// Forget the About panel (tests, which take every window off the list).
    func _forgetAboutPanel() { aboutPanel = nil }

    /// The application's About panel: its name, its version and its
    /// copyright, from the main bundle's Info.plist (`CFBundleName`,
    /// `CFBundleShortVersionString`, `CFBundleVersion`,
    /// `NSHumanReadableCopyright`), else the process name. Unverified
    /// against a reference (REFERENCE-SCREENS §5): the gallery's About
    /// panels are the Finder's "About This Mac", not an application's.
    @IBAction open func orderFrontStandardAboutPanel(_ sender: Any?) {
        if let p = aboutPanel { p.makeKeyAndOrderFront(nil); return }
        let info = Bundle.main.infoDictionary ?? [:]
        let name = info["CFBundleName"] as? String ?? ProcessInfo.processInfo.processName
        let short = info["CFBundleShortVersionString"] as? String
        let build = info["CFBundleVersion"] as? String
        let version: String? = switch (short, build) {
        case let (s?, b?) where s != b: "Version \(s) (\(b))"
        case let (s?, _): "Version \(s)"
        case let (nil, b?): "Version \(b)"
        default: nil
        }
        let copyright = info["NSHumanReadableCopyright"] as? String
        let lines: [(String, NSFont)] = [(name, .boldSystemFont(ofSize: 14))]
            + (version.map { [($0, NSFont.systemFont(ofSize: 10))] } ?? [])
            + (copyright.map { [($0, NSFont.systemFont(ofSize: 10))] } ?? [])
        let width: CGFloat = 260, lineHeight: CGFloat = 20
        let height = CGFloat(lines.count) * lineHeight + 40
        let panel = NSPanel(contentRect: NSRect(x: 0, y: 0, width: width, height: height),
                            styleMask: [.titled, .closable], backing: .buffered, defer: false)
        panel.isReleasedWhenClosed = false
        var y = height - 20 - lineHeight
        for (text, font) in lines {
            let field = NSTextField(frame: NSRect(x: 10, y: y, width: width - 20, height: lineHeight - 2))
            field.stringValue = text
            field.font = font
            field.alignment = .center
            field.isEditable = false
            field.isSelectable = false
            field.isBezeled = false
            field.isBordered = false
            panel.contentView?.addSubview(field)
            y -= lineHeight
        }
        panel.center()
        aboutPanel = panel
        panel.makeKeyAndOrderFront(nil)
    }

    // MARK: Events

    /// Queue `event`; it is dispatched on the next turn of the run loop.
    open func postEvent(_ event: NSEvent, atStart flag: Bool) {
        if flag { queue.insert(event, at: 0) } else { queue.append(event) }
        guard !drainScheduled else { return }
        drainScheduled = true
        _onNextLoopTurn { [weak self] in self?._drain() }
    }

    func _drain() {
        drainScheduled = false
        while !queue.isEmpty {
            sendEvent(queue.removeFirst())
        }
    }

    /// The next queued event matching `mask`, dequeued if asked; waits by
    /// running the loop until `expiration` (nil: don't wait). Controls track
    /// the mouse with this.
    open func nextEvent(matching mask: NSEvent.EventTypeMask, until expiration: Date?,
                        inMode mode: RunLoop.Mode, dequeue deqFlag: Bool) -> NSEvent? {
        func take() -> NSEvent? {
            guard let i = queue.firstIndex(where: { mask.contains(NSEvent.EventTypeMask(type: $0.type)) }) else { return nil }
            return deqFlag ? queue.remove(at: i) : queue[i]
        }
        if let e = take() { return e }
        guard let until = expiration else { return nil }
        while Date() < until {
            _turnLoop(mode: mode, before: until)
            if let e = take() { return e }
        }
        return nil
    }

    /// Dispatch an event: key equivalents first (⌘-keys go to the key
    /// window's views), then the event's window.
    /// The frontmost of our visible windows at `screenPoint`.
    func _window(at screenPoint: NSPoint) -> NSWindow? {
        let there = windows.filter { $0.isVisible && $0.frame.contains(screenPoint) }
        return there.first { $0.isKeyWindow } ?? there.last
    }

    open func sendEvent(_ event: NSEvent) {
        // Cocoa's run loop ends an undo event group after each event.
        defer { (event.window ?? keyWindow)?._undoManagerIfMade?.closeEventGroup() }
        // A drag we follow ourselves has the pointer and the keyboard.
        if let drag = _Drag.current, drag.follow(event) { return }
        // Under a modal loop only its window hears the pointer and keys
        // (Apple's page for `runModal(for:)`), and the panels that work then.
        // A release is let through, so that a press made before the loop
        // began (whose action began it) is ended in its own window.
        if let modal = modalWindow, _isInput(event.type), !_isRelease(event.type) {
            let target = event.window ?? keyWindow
            if target !== modal, !((target as? NSPanel)?.worksWhenModal ?? false) { return }
        }
        // A window with a sheet hanging from it hears nothing (the sheet has the keys).
        if _isInput(event.type), !_isRelease(event.type), let target = event.window ?? keyWindow, target.attachedSheet != nil {
            return
        }
        switch event.type {
        case .keyDown:
            if let t = MenuTracking.current {
                // A menu is open: its keys are its own.
                if t.keyMenu.keyDown(event) { return }
            }
            if event.modifierFlags.contains(.command) {
                if let k = keyWindow, k.performKeyEquivalent(with: event) { return }
                // The menu bar's keys are not the modal window's.
                if modalWindow == nil, let m = mainMenu, m.performKeyEquivalent(with: event) { return }
            }
            (event.window ?? keyWindow)?.sendEvent(event)
        case .keyUp, .flagsChanged:
            (event.window ?? keyWindow)?.sendEvent(event)
        case .applicationDefined:
            break
        default:
            event.window?.sendEvent(event)
        }
    }

    // MARK: Actions

    // MARK: Updating windows

    /// Have the windows brought up to date at the next turn, as one does
    /// after changing what the toolbar's validation goes by.
    open func setWindowsNeedUpdate(_ needUpdate: Bool) {
        guard needUpdate else { return }
        _onNextLoopTurn { [weak self] in self?.updateWindows() }
    }

    open func updateWindows() {
        for window in windows { window.update() }
    }

    /// Send `action` to `target`, or with a nil target to the first object
    /// that has it along the key window's responder chain, the key window's
    /// delegate, the main window's chain and delegate, the application and
    /// its delegate. With an explicit target that lacks the action this
    /// traps, as Cocoa raises "unrecognized selector".
    @discardableResult
    open func sendAction(_ action: Selector, to target: Any?, from sender: Any?) -> Bool {
        if let t = target as AnyObject? {
            Actions.send(action, to: t, from: sender)
            return true
        }
        guard let t = self.target(forAction: action, to: nil, from: sender) else { return false }
        Actions.send(action, to: t as AnyObject, from: sender)
        return true
    }

    /// Who would get `action` sent to `target` (nil: the responder chain).
    open func target(forAction action: Selector, to target: Any?, from sender: Any?) -> Any? {
        if let t = target as AnyObject? { return Actions.responds(t, to: action) ? t : nil }
        for candidate in responderChainForActions() where Actions.responds(candidate, to: action) {
            return candidate
        }
        return nil
    }

    /// The objects a nil-targeted action is offered to, in order.
    func responderChainForActions() -> [AnyObject] {
        var out: [AnyObject] = []
        func walk(_ w: NSWindow?) {
            guard let w else { return }
            var r: NSResponder? = w.firstResponder
            while let cur = r {
                if !out.contains(where: { $0 === cur }) { out.append(cur) }
                r = cur.nextResponder
            }
            if !out.contains(where: { $0 === w }) { out.append(w) }
            if let d = w.delegate, !out.contains(where: { $0 === d }) { out.append(d) }
            // A window controller's document gets the actions too (Save, Revert), as in Cocoa.
            if let doc = (w.delegate as? NSWindowController)?.document, !out.contains(where: { $0 === doc }) { out.append(doc) }
        }
        walk(keyWindow)
        if mainWindow !== keyWindow { walk(mainWindow) }
        out.append(self)
        if let d = delegate { out.append(d) }
        // New, Open… and the rest of the document actions, as in Cocoa, where the shared controller is in the chain.
        if !out.contains(where: { $0 === NSDocumentController.shared }) { out.append(NSDocumentController.shared) }
        return out
    }
}

/// Run an app: the shared application's run loop (Cocoa's
/// `NSApplicationMain`, without a nib: Phase 3 loads none).
@MainActor @discardableResult
public func NSApplicationMain(_ argc: Int32, _ argv: UnsafeMutablePointer<UnsafeMutablePointer<CChar>?>) -> Int32 {
    NSApplication.shared.run()
    return 0
}
