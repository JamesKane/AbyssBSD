// SPDX-License-Identifier: BSD-2-Clause
//
// NSRunningApplication (Apple's declarations; 10.6 in Apple's numbering):
// one running application, as the workspace knows it (PHASE4 S5.5).
//
// **Not as on a Mac** (PHASE4 §12, S5.5):
// - another application can't be activated, hidden or shown from here:
//   those return false. The WindowServer lets the one in front hand the
//   front on (S3.0), but nothing yet carries that to the other.
// - no key-value observing, no `icon`, `launchDate` or
//   `executableArchitecture`.
// - `forceTerminate()` ends the one process; an application made of several
//   keeps the rest. (The shell's Force Quit ends them all.)

import Foundation
@_spi(Otorongo) internal import OtoIPC

#if canImport(Glibc)
import Glibc
#endif

#if OTO_OBJC
@objc(NSRunningApplication) @objcMembers
#endif
public final class NSRunningApplication: NSObject, @unchecked Sendable {
    let record: _ApplicationRecord
    let center: _WorkspaceCenter

    init(record: _ApplicationRecord, center: _WorkspaceCenter) {
        self.record = record
        self.center = center
        super.init()
    }

    /// The running application whose process is `pid`.
    public convenience init?(processIdentifier pid: pid_t) {
        let center = _WorkspaceCenter.shared
        guard let found = center.application(process: pid) else { return nil }
        self.init(record: found.record, center: center)
    }

    /// This application.
    public class var current: NSRunningApplication { _WorkspaceCenter.shared.current }

    public class func runningApplications(withBundleIdentifier bundleIdentifier: String) -> [NSRunningApplication] {
        _WorkspaceCenter.shared.running.filter { $0.bundleIdentifier == bundleIdentifier }
    }

    // Two objects for one application are equal.
    public override func isEqual(_ object: Any?) -> Bool {
        (object as? NSRunningApplication)?.record === record
    }

    public override var hash: Int { ObjectIdentifier(record).hashValue }

    // MARK: What it is

    public var processIdentifier: pid_t { center.read { record.process > 0 ? record.process : -1 } }
    public var bundleIdentifier: String? { center.read { record.identity.bundleIdentifier } }
    public var localizedName: String? { center.read { record.identity.name } }
    public var bundleURL: URL? { center.read { record.identity.bundleURL } }
    public var executableURL: URL? { center.read { record.identity.executableURL } }
    public var activationPolicy: NSApplication.ActivationPolicy {
        center.read { record.identity.isAccessory ? .accessory : .regular }
    }

    // MARK: How it is

    /// In front.
    public var isActive: Bool {
        center.unlistedOwnState(record)?.isActive ?? center.read { record.isActive }
    }
    public var ownsMenuBar: Bool { isActive }
    public var isHidden: Bool {
        center.unlistedOwnState(record)?.isHidden ?? center.read { record.isHidden }
    }
    /// An application is listed once it has a window or menus, which is
    /// taken for its having launched.
    public var isFinishedLaunching: Bool {
        center.unlistedOwnState(record)?.hasLaunched ?? center.read { record.wasListed }
    }

    public var isTerminated: Bool {
        center.read {
            if record.isTerminated { return true }
            // One just launched and not yet listed has only its process to
            // go by.
            guard !record.wasListed, !record.isCurrent, record.process > 0,
                  !center.system.processExists(record.process) else { return false }
            // For good: the number comes round again.
            record.isTerminated = true
            return true
        }
    }

    // MARK: What can be asked of it

    /// Only this application can bring itself forward from here; false for
    /// another.
    @discardableResult
    public func activate(options: NSApplication.ActivationOptions = []) -> Bool {
        ifCurrent { $0.activate() }
    }

    @discardableResult
    public func activate(from application: NSRunningApplication,
                         options: NSApplication.ActivationOptions = []) -> Bool {
        activate(options: options)
    }

    @discardableResult
    public func hide() -> Bool { ifCurrent { $0.hide(nil) } }

    @discardableResult
    public func unhide() -> Bool { ifCurrent { $0.unhide(nil) } }

    private func ifCurrent(_ body: @escaping @MainActor @Sendable (NSApplication) -> Void) -> Bool {
        guard record.isCurrent else { return false }
        center.system.onHome { body(NSApplication.shared) }
        return true
    }

    /// Ask the application to quit: true when it was asked. It may say no,
    /// and goes in its own time. One with no application service (a port, or
    /// one whose service isn't up yet) is sent `SIGTERM`. False when its
    /// process can't be told to be still running what it was.
    @discardableResult
    public func terminate() -> Bool {
        if record.isCurrent {
            // After this returns, as another's would be.
            center.system.later { NSApplication.shared.terminate(nil) }
            return true
        }
        guard let target = otherProcess() else { return false }
        return center.system.quit(target.process, target.program)
    }

    /// End it now.
    @discardableResult
    public func forceTerminate() -> Bool {
        if record.isCurrent { return center.system.kill(getpid()) }
        guard let target = otherProcess() else { return false }
        return center.system.kill(target.process)
    }

    private func otherProcess() -> (process: Int32, program: String)? {
        isTerminated ? nil : center.signalTarget(record)
    }

    public override var description: String {
        "<NSRunningApplication: \(bundleIdentifier ?? localizedName ?? "?") pid \(processIdentifier)>"
    }
}
