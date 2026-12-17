// SPDX-License-Identifier: BSD-2-Clause
//
// Where panes keep what they set for the user (not what is system-wide: that
// goes through `settings-helper`). One defaults suite, so that a test or a
// second user can have its own; the keys are Jaguar's where it had one.

import Foundation

public final class PreferenceStore: @unchecked Sendable {
    public let defaults: UserDefaults

    public init(suiteName: String? = nil) {
        defaults = suiteName.flatMap { UserDefaults(suiteName: $0) } ?? .standard
    }

    public func string(_ key: String, default value: String) -> String { defaults.string(forKey: key) ?? value }
    public func set(_ value: String, for key: String) { defaults.set(value, forKey: key) }
    public func int(_ key: String, default value: Int) -> Int { defaults.object(forKey: key) as? Int ?? value }
    public func set(_ value: Int, for key: String) { defaults.set(value, forKey: key) }
    public func bool(_ key: String, default value: Bool) -> Bool { defaults.object(forKey: key) as? Bool ?? value }
    public func set(_ value: Bool, for key: String) { defaults.set(value, forKey: key) }
    public func double(_ key: String, default value: Double) -> Double { defaults.object(forKey: key) as? Double ?? value }
    public func set(_ value: Double, for key: String) { defaults.set(value, forKey: key) }
    public func remove(_ key: String) { defaults.removeObject(forKey: key) }
}
