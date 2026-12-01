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

import Foundation
#if canImport(Glibc)
import Glibc
#endif
@_spi(Otorongo) internal import OtoIPC

#if OTO_OBJC
@objc(NSWorkspace) @objcMembers
#endif
public final class NSWorkspace: NSObject {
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

    public final class OpenConfiguration: NSObject, @unchecked Sendable {
        /// Kept, not acted on (see the header).
        public var activates = true
        /// Start another though one is running.
        public var createsNewApplicationInstance = false
    }

    // MARK: Files

    /// Folder names that are shown as one file.
    private static let packageExtensions: Set<String> = ["app", "bundle", "framework", "pkg", "rtfd"]

    /// Whether the folder at `fullPath` is shown as one file.
    public func isFilePackage(atPath fullPath: String) -> Bool {
        _fileKind(fullPath) == .package || _fileKind(fullPath) == .application
    }

    /// The picture for the file at `fullPath`, 32 points square: by what it
    /// is, from the theme. (Not here: a file's own or its type's icon, and an
    /// application bundle's.)
    public func icon(forFile fullPath: String) -> NSImage {
        let name = switch _fileKind(fullPath) {
        case .volume: "icon.disk"
        case .folder, .package: "icon.folder"
        case .application: "icon.application"
        case .document, .special, nil: "icon.document"
        }
        let size = NSSize(width: 32, height: 32)
        return NSImage(themeIcon: name, size: size) ?? NSImage(size: size)
    }

    private enum FileKind { case volume, folder, package, application, document, special }

    /// What is at `path`, from its status alone: nothing is opened (a pipe
    /// would wait for its other end). Links are followed.
    private func _fileKind(_ path: String) -> FileKind? {
        if path == "/" { return .volume }
        var status = stat()
        guard stat(path, &status) == 0 else { return nil }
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
    /// open it with, which is then asked. Only files: no other URLs.
    @discardableResult
    public func open(_ url: URL) -> Bool {
        guard url.isFileURL else { return false }
        let path = url.path
        let kind = _fileKind(path)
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

    /// The application that opens what is at `url`; nil when there is no
    /// document there.
    public func urlForApplication(toOpen url: URL) -> URL? {
        guard url.isFileURL, _fileKind(url.path) == .document else { return nil }
        return center.system.handler(url.path).map { URL(fileURLWithPath: $0.path) }
    }

    /// Open the application at `applicationURL`: one already running is told
    /// it was opened again, else it is started. The handler is called on a
    /// thread of its own.
    public func openApplication(at applicationURL: URL, configuration: OpenConfiguration,
                                completionHandler: (@Sendable (NSRunningApplication?, (any Error)?) -> Void)? = nil) {
        center.open(path: applicationURL.isFileURL ? applicationURL.path : "",
                    another: configuration.createsNewApplicationInstance) { result in
            switch result {
            case .success(let application): completionHandler?(application, nil)
            case .failure(let error): completionHandler?(nil, error)
            }
        }
    }

    @discardableResult
    public func openApplication(at applicationURL: URL,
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
