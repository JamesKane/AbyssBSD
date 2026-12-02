// SPDX-License-Identifier: BSD-2-Clause
//
// NSWorkspace (Apple's declarations), the part the Finder needs (PHASE4
// S5.5): what is running, being told as that changes, and opening
// applications. The WindowServer says what runs (otorongo-workspace-v1) and
// `lsd` what each is.
//
// **Not as on a Mac** (PHASE4 §12, S5.5 and S5.6):
// - `open(_:)` takes files alone, no other URLs, and tells a document's type
//   by its name's extension.
// - an application already running is told it was opened again and doesn't
//   come forward by itself unless it does so on being told.
// - `OpenConfiguration.activates` is not acted on: a new application's first
//   window comes forward as any does.
// - will-launch is never posted, there is no key-value observing, and an
//   application's launch is posted once it has a window or menus.
// - off the application's own thread, nothing is listed until it has first
//   been asked for there.
// - `open(_:)` answers true once there is something to open the file with,
//   before it is opened, as Apple's boolean does; the outcome is the
//   completion-handler forms' (`open(_:configuration:completionHandler:)` and
//   `open(_:withApplicationAt:configuration:completionHandler:)`), which wait
//   for the application to say whether it took the files (up to 30 s).
// - `OpenConfiguration` keeps what Apple's page lists, and acts on
//   `createsNewApplicationInstance` alone: `activates`, `hides`, `hidesOthers`,
//   `arguments`, `environment`, `addsToRecentItems`, `promptsUserIfNeeded`,
//   `allowsRunningApplicationSubstitution` (an application is found by its
//   identifier wherever it is), `requiresUniversalLinks` and `isForPrinting`
//   are kept, not acted on; there is no `appleEvent` or `architecture`.

import Foundation
#if canImport(Glibc)
import Glibc
#endif
@_spi(Otorongo) internal import OtoIPC

#if OTO_OBJC
@objc(NSWorkspace) @objcMembers
#endif
/// `@unchecked Sendable`: `final`, and its one stored property is the
/// workspace centre, which guards its own state with a lock (it is called
/// from background threads, as `NSWorkspace` documents).
public final class NSWorkspace: NSObject, @unchecked Sendable {
    public nonisolated(unsafe) static let shared = NSWorkspace(center: .shared)

    private let center: _WorkspaceCenter

    init(center: _WorkspaceCenter) {
        self.center = center
        super.init()
    }

    /// Where the workspace's notifications are posted, and only they. Asking
    /// for it starts the listing, as an observer wants.
    public var notificationCenter: NotificationCenter {
        center.start()
        return center.notifications
    }

    /// The running applications, in the order they came. The shell's own
    /// processes aren't among them.
    public var runningApplications: [NSRunningApplication] { center.running }

    /// The application in front.
    public var frontmostApplication: NSRunningApplication? { center.running.first(where: \.isActive) }
    /// The one whose menus the bar shows: the one in front.
    public var menuBarOwningApplication: NSRunningApplication? { frontmostApplication }

    /// Hide every application but this one; heard only while this one is in
    /// front. From the main thread.
    public func hideOtherApplications() {
        center.system.onHome { NSApplication.shared.hideOtherApplications(nil) }
    }

    // MARK: Notifications

    /// Declared for Mac source; never posted.
    public static let willLaunchApplicationNotification =
        Notification.Name("NSWorkspaceWillLaunchApplicationNotification")
    public static let didLaunchApplicationNotification =
        Notification.Name("NSWorkspaceDidLaunchApplicationNotification")
    public static let didTerminateApplicationNotification =
        Notification.Name("NSWorkspaceDidTerminateApplicationNotification")
    public static let didActivateApplicationNotification =
        Notification.Name("NSWorkspaceDidActivateApplicationNotification")
    public static let didDeactivateApplicationNotification =
        Notification.Name("NSWorkspaceDidDeactivateApplicationNotification")
    public static let didHideApplicationNotification =
        Notification.Name("NSWorkspaceDidHideApplicationNotification")
    public static let didUnhideApplicationNotification =
        Notification.Name("NSWorkspaceDidUnhideApplicationNotification")
    /// The key for the application a notification is about.
    public static let applicationUserInfoKey = "NSWorkspaceApplicationKey"

    // MARK: Applications

    /// How an application or URL is to be opened (Apple's page lists these
    /// members; the header says which are acted on).
    open class OpenConfiguration: NSObject, NSCopying, @unchecked Sendable {
        /// Kept, not acted on (see the header).
        open var activates = true
        /// Start another though one is running.
        open var createsNewApplicationInstance = false
        open var addsToRecentItems = true
        open var hides = false
        open var hidesOthers = false
        open var promptsUserIfNeeded = true
        open var allowsRunningApplicationSubstitution = true
        open var requiresUniversalLinks = false
        open var isForPrinting = false
        open var arguments: [String] = []
        open var environment: [String: String] = [:]

        public required override init() { super.init() }

        open func copy(with zone: NSZone? = nil) -> Any {
            let other = Self()
            other.activates = activates
            other.createsNewApplicationInstance = createsNewApplicationInstance
            other.addsToRecentItems = addsToRecentItems
            other.hides = hides
            other.hidesOthers = hidesOthers
            other.promptsUserIfNeeded = promptsUserIfNeeded
            other.allowsRunningApplicationSubstitution = allowsRunningApplicationSubstitution
            other.requiresUniversalLinks = requiresUniversalLinks
            other.isForPrinting = isForPrinting
            other.arguments = arguments
            other.environment = environment
            return other
        }
    }

    // MARK: Files

    /// Folder names that are shown as one file.
    private static let packageExtensions: Set<String> = ["app", "bundle", "framework", "pkg", "rtfd"]

    /// Whether the folder at `fullPath` is shown as one file.
    public func isFilePackage(atPath fullPath: String) -> Bool {
        let kind = Self._fileKind(fullPath)
        return kind == .package || kind == .application
    }

    /// The picture for the file at `fullPath`, 32 points square: by what it
    /// is, from the theme. (Not here: a file's own or its type's icon, and an
    /// application bundle's.)
    public func icon(forFile fullPath: String) -> NSImage {
        Self._icon(named: _iconName(forFile: fullPath))
    }

    /// The theme's icon for what is at `fullPath`: asks the file system
    /// once, which may be slow, so a caller on a thread that must not wait
    /// asks this elsewhere and makes the picture where it may.
    func _iconName(forFile fullPath: String) -> String {
        switch Self._fileKind(fullPath) {
        case .volume: "icon.disk"
        case .folder, .package: "icon.folder"
        case .application: "icon.application"
        case .document, .special, nil: "icon.document"
        }
    }

    static func _icon(named name: String) -> NSImage {
        let size = NSSize(width: 32, height: 32)
        return NSImage(themeIcon: name, size: size) ?? NSImage(size: size)
    }

    /// How many times the file system has been asked what a path is, by this
    /// thread (for tests, which count their own: other threads ask too).
    static var _kindLookups: Int {
        get { (Thread.current.threadDictionary["otoKindLookups"] as? Int) ?? 0 }
        set { Thread.current.threadDictionary["otoKindLookups"] = newValue }
    }

    private enum FileKind { case volume, folder, package, application, document, special }

    /// What is at `path`, from its status alone: nothing is opened (a pipe
    /// would wait for its other end). Links are followed.
    private static func _fileKind(_ path: String) -> FileKind? {
        Self._kindLookups += 1
        if path == "/" { return .volume }
        var status = stat()
        guard unsafe stat(path, &status) == 0 else { return nil }
        guard status.st_mode & S_IFMT == S_IFDIR else {
            // A pipe, a socket or a device is no document: what opened one
            // could wait for ever.
            return status.st_mode & S_IFMT == S_IFREG ? .document : .special
        }
        let suffix = (path as NSString).pathExtension.lowercased()
        if suffix == "app" { return .application }
        return Self.packageExtensions.contains(suffix) ? .package : .folder
    }

    // MARK: Opening

    public func urlForApplication(withBundleIdentifier bundleIdentifier: String) -> URL? {
        center.system.find(.identifier(bundleIdentifier)).map { URL(fileURLWithPath: $0.path) }
    }

    /// Open what is at `url`: an application is started or told it was
    /// opened again, a folder is shown in the Finder, and a document goes to
    /// the application that opens its type. True once there is something to
    /// open it with, which is then asked, as Apple's boolean answers before
    /// the application has; whether it took the file is for
    /// `open(_:configuration:completionHandler:)` to say. Only files: no
    /// other URLs.
    @discardableResult
    public func open(_ url: URL) -> Bool {
        guard url.isFileURL else { return false }
        let path = url.path
        let kind = Self._fileKind(path)
        switch kind {
        case nil, .special:
            return false
        case .folder, .volume:
            return center.system.showInFinder([path])
        default:
            break
        }
        // Only a bundle or a port's entry can be an application: `lsd` isn't
        // asked about any other file's path.
        if path.hasSuffix(".app") || path.hasSuffix(".desktop"), center.system.find(.path(path)) != nil {
            openApplication(at: url, configuration: OpenConfiguration())
            return true
        }
        guard kind == .document, let handler = center.system.handler(path) else { return false }
        center.open(path: handler.path, files: [path], another: false) { _ in }
        return true
    }

    /// Open what is at `url` as `open(_:)` does, and say how it went: the
    /// application it was opened in, or why it wasn't, once the application
    /// has answered whether it took the file (the Finder, for a folder).
    /// Callable from any thread; the handler is called on a thread of its
    /// own. For a folder the application is the Finder, which showed it.
    public func open(_ url: URL, configuration: OpenConfiguration, completionHandler: (@Sendable (NSRunningApplication?, (any Error)?) -> Void)? = nil) {
        let another = configuration.createsNewApplicationInstance
        let done = Self._finished(completionHandler)
        let unlaunchable = Self._cannot(configuration)
        guard url.isFileURL else { return done(.failure(_WorkspaceError("only files are opened here"))) }
        center.system.inBackground { [center = self.center] in
            let path = url.path
            let kind = Self._fileKind(path)
            switch kind {
            case nil:
                return done(.failure(_WorkspaceError("there is nothing at \(path)")))
            case .special:
                return done(.failure(_WorkspaceError("\(path) is not a document")))
            case .folder, .volume:
                switch center.system.showInFinderAndWait([path]) {
                case .taken:
                    // Apple's handler is given the application the URL was
                    // opened in, which for a folder is the Finder: found as
                    // the one that took it.
                    let id = "com.otorongo.finder"
                    if let process = center.system.finderProcess(), let said = center.system.find(.identifier(id)) {
                        done(.success(center.application(forProcess: process, as: said)))
                    } else if let listed = center.running.first(where: { $0.bundleIdentifier == id }) {
                        done(.success(listed))
                    } else {
                        done(.failure(_WorkspaceError("the Finder showed it, but is not known as an application")))
                    }
                case .noService:
                    done(.failure(_WorkspaceError("no Finder runs to show a folder")))
                case .failed(let why):
                    done(.failure(_WorkspaceError("the Finder didn\u{2019}t take it: \(why)")))
                }
                return
            default:
                break
            }
            if path.hasSuffix(".app") || path.hasSuffix(".desktop"), center.system.find(.path(path)) != nil {
                return center.open(path: path, another: another, unlaunchable: unlaunchable) { done($0.map { $0 }) }
            }
            guard kind == .document, let handler = center.system.handler(path) else {
                return done(.failure(_WorkspaceError("no application opens \(path)")))
            }
            center.open(path: handler.path, files: [path], another: another, unlaunchable: unlaunchable) { done($0.map { $0 }) }
        }
    }

    @discardableResult
    nonisolated(nonsending) public func open(_ url: URL, configuration: OpenConfiguration) async throws -> NSRunningApplication {
        try await Self._await { handler in self.open(url, configuration: configuration, completionHandler: handler) }
    }

    /// Open `urls` in the application at `applicationURL` (started if it
    /// isn't running), and say how it went. Files and folders only: nothing
    /// else can be handed over. The handler is called when the application
    /// has said whether it took them.
    public func open(_ urls: [URL], withApplicationAt applicationURL: URL, configuration: OpenConfiguration,
                     completionHandler: (@Sendable (NSRunningApplication?, (any Error)?) -> Void)? = nil) {
        let another = configuration.createsNewApplicationInstance
        let done = Self._finished(completionHandler)
        let unlaunchable = Self._cannot(configuration)
        guard applicationURL.isFileURL else {
            return done(.failure(_WorkspaceError("there is no application there")))
        }
        center.system.inBackground { [center = self.center] in
            var paths: [String] = []
            for url in urls {
                guard url.isFileURL else { return done(.failure(_WorkspaceError("only files are opened here"))) }
                switch Self._fileKind(url.path) {
                case nil: return done(.failure(_WorkspaceError("there is nothing at \(url.path)")))
                case .special: return done(.failure(_WorkspaceError("\(url.path) is not a document")))
                default: paths.append(url.path)
                }
            }
            center.open(path: applicationURL.path, files: paths, another: another, unlaunchable: unlaunchable) { done($0.map { $0 }) }
        }
    }

    @discardableResult
    nonisolated(nonsending) public func open(_ urls: [URL], withApplicationAt applicationURL: URL,
                     configuration: OpenConfiguration) async throws -> NSRunningApplication {
        try await Self._await { handler in
            self.open(urls, withApplicationAt: applicationURL, configuration: configuration, completionHandler: handler)
        }
    }

    /// Why a configuration can't be carried out when an instance is started:
    /// Apple's pages have its `arguments` and `environment` go to the new
    /// instance, and `lsd` starts an application with the files alone, so
    /// asking for either fails a call that would start one, rather than
    /// dropping them. An application already running, and not asked to be
    /// started again, is only told of the files (the pages apply them to a
    /// new instance alone), so they are ignored there.
    static func _cannot(_ configuration: OpenConfiguration) -> _WorkspaceError? {
        configuration.arguments.isEmpty && configuration.environment.isEmpty ? nil
            : _WorkspaceError("launch arguments and environment aren\u{2019}t passed to what is started here")
    }

    /// `handler` as one function of a result.
    private static func _finished(_ handler: (@Sendable (NSRunningApplication?, (any Error)?) -> Void)?)
        -> @Sendable (Result<NSRunningApplication?, _WorkspaceError>) -> Void {
        { result in
            switch result {
            case .success(let application): handler?(application, nil)
            case .failure(let error): handler?(nil, error)
            }
        }
    }

    /// The `async` form of a completion-handler call.
    private nonisolated(nonsending) static func _await(_ call: (@escaping @Sendable (NSRunningApplication?, (any Error)?) -> Void) -> Void) async throws
        -> NSRunningApplication {
        try await withCheckedThrowingContinuation { continuation in
            call { application, error in
                if let application {
                    continuation.resume(returning: application)
                } else {
                    continuation.resume(throwing: error ?? _WorkspaceError("the application isn\u{2019}t known yet"))
                }
            }
        }
    }

    /// The application that opens what is at `url`; nil when there is no
    /// document there.
    public func urlForApplication(toOpen url: URL) -> URL? {
        guard url.isFileURL, Self._fileKind(url.path) == .document else { return nil }
        return center.system.handler(url.path).map { URL(fileURLWithPath: $0.path) }
    }

    /// Open the application at `applicationURL`: one already running is told
    /// it was opened again, else it is started. The handler is called on a
    /// thread of its own.
    public func openApplication(at applicationURL: URL, configuration: OpenConfiguration,
                                completionHandler: (@Sendable (NSRunningApplication?, (any Error)?) -> Void)? = nil) {
        center.open(path: applicationURL.isFileURL ? applicationURL.path : "",
                    another: configuration.createsNewApplicationInstance,
                    unlaunchable: Self._cannot(configuration)) { result in
            switch result {
            case .success(let application): completionHandler?(application, nil)
            case .failure(let error): completionHandler?(nil, error)
            }
        }
    }

    @discardableResult
    nonisolated(nonsending) public func openApplication(at applicationURL: URL,
                                configuration: OpenConfiguration) async throws -> NSRunningApplication {
        try await withCheckedThrowingContinuation { continuation in
            openApplication(at: applicationURL, configuration: configuration) { application, error in
                if let application {
                    continuation.resume(returning: application)
                } else {
                    continuation.resume(throwing: error ?? _WorkspaceError("it couldn't be opened"))
                }
            }
        }
    }
}

/// Why an application couldn't be opened.
struct _WorkspaceError: LocalizedError, Equatable {
    var errorDescription: String?
    init(_ why: String) { errorDescription = why }
}
