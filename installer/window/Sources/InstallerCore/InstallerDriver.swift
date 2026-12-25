// SPDX-License-Identifier: BSD-2-Clause
//
// Drives the window through an install from a script, for the boot case
// (docs/system/installer.md §4.7), which cannot click: it sets what a person would
// have typed or picked, and presses Continue through the button itself, so
// each step's checks and requests are the ones a person's clicks make.
// `Installer` runs one when ABYSS_INSTALLER_DRIVE names a script.

import AppKit
import Foundation
import InstallKit

/// What the script says to choose: a property list of strings (and `swapMiB`).
public struct DriveScript: Sendable, Equatable {
    public var disk: String
    public var desktop: Desktop
    public var layout: Layout
    public var fullName: String
    public var shortName: String
    public var password: String
    public var hostname: String
    public var timezone: String
    /// The answer to the clock question; nil leaves the window's default.
    public var clockIsUTC: Bool?
    public var keymap: String
    public var swapMiB: UInt64

    public init(disk: String, desktop: Desktop = .otorongo, layout: Layout = .ufs, fullName: String, shortName: String = "",
                password: String, hostname: String = "abyss", timezone: String = "UTC", keymap: String = "us",
                swapMiB: UInt64 = 2048, clockIsUTC: Bool? = nil) {
        self.disk = disk; self.desktop = desktop; self.layout = layout; self.fullName = fullName; self.shortName = shortName
        self.password = password; self.hostname = hostname; self.timezone = timezone; self.keymap = keymap
        self.swapMiB = swapMiB; self.clockIsUTC = clockIsUTC
    }

    /// The script in a property list's bytes; nil when a required key is missing or the wrong kind.
    public init?(propertyList data: [UInt8]) {
        guard let root = unsafe try? PropertyListSerialization.propertyList(from: Data(data), format: nil)
                as? [String: Any],
              let disk = root["disk"] as? String, let fullName = root["fullName"] as? String,
              let password = root["password"] as? String else { return nil }
        let desktop = (root["desktop"] as? String).map { Desktop(rawValue: $0) } ?? .otorongo
        let layout = (root["layout"] as? String).map { Layout(rawValue: $0) } ?? .ufs
        guard let desktop, let layout else { return nil }
        self.init(disk: disk, desktop: desktop, layout: layout, fullName: fullName, shortName: root["shortName"] as? String ?? "",
                  password: password, hostname: root["hostname"] as? String ?? "abyss",
                  timezone: root["timezone"] as? String ?? "UTC", keymap: root["keymap"] as? String ?? "us",
                  swapMiB: (root["swapMiB"] as? Int).map { UInt64(max(0, $0)) } ?? 2048,
                  clockIsUTC: root["clockIsUTC"] as? Bool)
    }
}

/// One step at a time: `step()` does what the showing pane needs and reports whether the drive has ended.
@MainActor
public final class InstallerDriver {
    public enum Outcome: Equatable, Sendable {
        case done(device: String)
        case stopped(String)
    }

    let controller: InstallerWindowController
    let script: DriveScript
    let say: (String) -> Void
    /// The pane Continue was last pressed on: pressed once per showing, as a person would.
    private var pressedOn: Pane?
    private var shown: Pane?
    public private(set) var outcome: Outcome?

    public init(controller: InstallerWindowController, script: DriveScript,
                say: @escaping (String) -> Void = { FileHandle.standardError.write(Data("Installer: \($0)\n".utf8)) }) {
        self.controller = controller; self.script = script; self.say = say
    }

    /// Acts on the pane showing now; true once the install has ended either way.
    @discardableResult
    public func step() -> Bool {
        if outcome != nil { return true }
        let model = controller.model
        if model.pane != shown {
            shown = model.pane
            pressedOn = nil
            say(model.pane.label)
        }
        switch model.pane {
        case .introduction, .readMe:
            press()
        case .license:
            // The sheet's Agree, as the person's answer.
            controller.fill { $0.agreed = true }
            press()
        case .destination:
            guard let facts = model.facts else { return false }
            guard let i = facts.disks.firstIndex(where: { $0.device == script.disk }) else {
                return end(.stopped("no disk \(script.disk) is offered"))
            }
            if model.disk != i { controller.choose(disk: i) }
            if let why = facts.disks[i].unavailable { return end(.stopped("\(script.disk): \(why)")) }
            press()
        case .installationType:
            let s = script
            guard model.facts?.layouts.contains(s.layout) ?? false else {
                return end(.stopped("the \(s.layout.rawValue) layout is not offered"))
            }
            controller.fill { $0.desktop = s.desktop; $0.layout = s.layout; $0.swapMiB = s.swapMiB }
            press()
        case .account:
            if let why = model.refusal { return end(.stopped(why)) }
            guard pressedOn != .account else { return false }   // check asked; waiting for its answer
            let s = script
            controller.fill {
                $0.fullName = s.fullName; $0.shortName = s.shortName
                $0.password = s.password; $0.verify = s.password
                $0.hostname = s.hostname; $0.timezone = s.timezone; $0.keymap = s.keymap
                if let utc = s.clockIsUTC { $0.clockIsUTC = utc }
            }
            if let why = controller.model.needs(.account) { return end(.stopped(why)) }
            press()
        case .installing:
            if case .running(let i, let n, let purpose) = model.progress, n > 1 {
                let line = "\(i + 1) of \(n): \(purpose)"
                if line != lastProgress { lastProgress = line; say(line) }
            }
        case .finishUp:
            switch model.progress {
            case .done(let device): return end(.done(device: device))
            case .stopped(let why): return end(.stopped(why))
            case .notStarted, .running: return end(.stopped("Finish Up with no result"))
            }
        }
        return false
    }

    private var lastProgress = ""

    private func press() {
        guard pressedOn != controller.model.pane else { return }
        pressedOn = controller.model.pane
        controller.next.performClick(nil)
    }

    private func end(_ o: Outcome) -> Bool {
        outcome = o
        switch o {
        case .done(let device): say("done: \(device)")
        case .stopped(let why): say("stopped: \(why)")
        }
        return true
    }

    /// Steps on the main queue every `interval` seconds until the drive ends.
    public func run(every interval: Double = 0.5) {
        if step() { return }
        DispatchQueue.main.asyncAfter(deadline: .now() + interval) {
            MainActor.assumeIsolated { self.run(every: interval) }
        }
    }
}
