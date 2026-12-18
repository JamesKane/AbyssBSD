// SPDX-License-Identifier: BSD-2-Clause
//
// Locking the screen when the session has been idle (PHASE6 S3). The setting is Screen Effects' (its
// Activation tab): the time until the effect starts, and whether waking it asks for the account's password.
// The effects are not built, so what starts at that time is the screen lock; and it starts only when the
// password is asked for, since an idle screen with no password to ask has nothing to guard.
//
// The pane keeps its settings in the `org.otorongo.screensaver` domain, a property list in the user's
// configuration folder like the Dock's. It is read here as bytes, not through a cached `UserDefaults`, since
// another process wrote it; the folder is watched for the change.

import Foundation
import WaylandClient

package struct IdleLockSettings: Equatable, Sendable {
    /// Seconds of idleness before the lock; nil for never.
    package var seconds: UInt32?
    package init(seconds: UInt32? = nil) { self.seconds = seconds }

    /// The domain Screen Effects writes (`ScreenEffectsKeys.domain`).
    package static let domain = "org.otorongo.screensaver"
    /// What the pane stores the time and the question under (`ScreenEffectsKeys`).
    static let idleTime = "idleTime", askForPassword = "askForPassword"
    /// The longest time believed: a day. A stored number past it is a mistake, and means never.
    static let longest = 86_400

    /// The file of the domain: in `$XDG_CONFIG_HOME` when that is an absolute path, else `~/.config`.
    package static func path(home: String, environment: [String: String]) -> String {
        var dir = home + "/.config"
        if let x = environment["XDG_CONFIG_HOME"], x.utf8.first == UInt8(ascii: "/") { dir = x }
        return dir + "/" + domain + ".plist"
    }

    /// What the property list `data` asks for; nothing when it is missing or not the expected shape.
    package init(plist data: Data?) {
        guard let data, data.count <= 1 << 20,
              let root = unsafe try? PropertyListSerialization.propertyList(from: data, format: nil) as? [String: Any],
              (root[Self.askForPassword] as? Int) == 1,
              let t = root[Self.idleTime] as? Int, t > 0, t <= Self.longest else { self.init(); return }
        self.init(seconds: UInt32(t))
    }
}

/// Keeps one idle watch armed for the time in the settings, and asks for the lock when the watch fires.
/// `arm` makes the watch (an `IdleWatch` whose delegate is this) and is not called for a time that has not changed.
@MainActor
package final class IdleLock: IdleWatchDelegate {
    private let read: () -> IdleLockSettings
    private let arm: (UInt32, IdleLock) -> AnyObject?
    private let lock: () -> Void
    private var watch: AnyObject?
    package private(set) var armedSeconds: UInt32?
    package var trace: (String) -> Void = { _ in }
    /// What the owner wants kept as long as this is (the file watcher).
    package var retained: [Any] = []

    package init(read: @escaping () -> IdleLockSettings, arm: @escaping (UInt32, IdleLock) -> AnyObject?,
                 lock: @escaping () -> Void) {
        self.read = read; self.arm = arm; self.lock = lock
    }

    /// Read the settings again; arm, re-arm or let go the watch to match.
    package func reload() {
        let seconds = read().seconds
        guard seconds != armedSeconds else { return }
        watch = nil
        armedSeconds = seconds
        if let seconds {
            watch = arm(seconds, self)
            trace("idle lock after \(seconds) s\(watch == nil ? " (no idle notification here)" : "")")
        } else {
            trace("idle lock off")
        }
    }

    nonisolated package func idleWatchIdled(_ watch: IdleWatch) {
        MainActor.assumeIsolated {
            trace("idle")
            lock()
        }
    }

    nonisolated package func idleWatchResumed(_ watch: IdleWatch) {}
}
