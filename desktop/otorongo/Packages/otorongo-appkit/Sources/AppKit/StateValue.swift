// SPDX-License-Identifier: BSD-2-Clause
//
// A cell's or menu item's on, off or mixed state. Jaguar spelled the values
// `NSOnState`, `NSOffState` and `NSMixedState` (integers); the modern SDK
// spells the type `NSControl.StateValue` (10.13) with `.on`, `.off` and
// `.mixed`. Both spellings are here; `NSControl` adds its nested alias where
// it is declared.

public struct NSControlStateValue: RawRepresentable, Hashable, Sendable {
    public let rawValue: Int
    public init(rawValue: Int) { self.rawValue = rawValue }
    public init(_ rawValue: Int) { self.rawValue = rawValue }

    public static let mixed = NSControlStateValue(rawValue: -1)
    public static let off = NSControlStateValue(rawValue: 0)
    public static let on = NSControlStateValue(rawValue: 1)
}

/// Jaguar's names for the states.
public let NSMixedState = NSControlStateValue.mixed
public let NSOffState = NSControlStateValue.off
public let NSOnState = NSControlStateValue.on
