// SPDX-License-Identifier: BSD-2-Clause
//
// AppKit (PHASE3.md): Jaguar's Cocoa, in the modern SDK's Swift spellings.
// The API shape comes from Apple's public documentation only (PHASE3 §3,
// clean room). Classes later than 10.2 are marked where they appear.
//
// Every public class carries, for the Objective-C face of Phase 8:
//
//     #if OTO_OBJC
//     @objc(Name) @objcMembers
//     #endif
//
// Nothing builds with OTO_OBJC yet.

@_exported import Foundation
@_exported import CoreGraphics
@_exported import OtoRuntime
@_exported import CAppKit

// The modern SDK's nested names for the C enums and option sets
// (CAppKit.h).

extension NSEvent {
    public typealias EventType = NSEventType
    public typealias EventTypeMask = NSEventMask
    public typealias ModifierFlags = NSEventModifierFlags
}

extension NSWindow {
    public typealias StyleMask = NSWindowStyleMask
    public typealias BackingStoreType = NSBackingStoreType
    public typealias OrderingMode = NSWindowOrderingMode
}

extension NSView {
    public typealias AutoresizingMask = NSAutoresizingMaskOptions
    public typealias BackgroundStyle = NSBackgroundStyle
}

extension NSBackgroundStyle {
    /// Apple's pages: `light` is a light background, which dark content
    /// contrasts well with; `dark` a dark one, which light content does.
    /// They are static properties there, and here too. **Unverified:** that
    /// they are `normal` and `emphasized` (the pages say a table drawing a
    /// selected row sets a cell's style to dark, and that emphasized is for
    /// selection; they give no values).
    public static var light: NSBackgroundStyle { .normal }
    public static var dark: NSBackgroundStyle { .emphasized }
}

extension NSWindow {
    public typealias ButtonType = NSWindowButton
}

extension NSTableView {
    public typealias RowSizeStyle = NSTableViewRowSizeStyle
}

extension NSSegmentedControl {
    public typealias SwitchTracking = NSSegmentSwitchTracking
}

extension NSTableView {
    public typealias DropOperation = NSTableViewDropOperation
    public typealias DraggingDestinationFeedbackStyle = NSTableViewDraggingDestinationFeedbackStyle
}

extension NSAlert {
    public typealias Style = NSAlertStyle
}

extension NSApplication {
    public typealias ModalResponse = NSModalResponse
    public typealias TerminateReply = NSApplicationTerminateReply
    public typealias DelegateReply = NSApplicationDelegateReply
    public typealias ActivationOptions = NSApplicationActivationOptions
    public typealias ActivationPolicy = NSApplicationActivationPolicy
}

extension NSEventMask {
    /// The mask matching events of `type` (10.12 spelling).
    public init(type: NSEventType) { self.init(rawValue: 1 << UInt64(type.rawValue)) }
}

extension NSWindowStyleMask {
    /// No title bar and no frame (`NSBorderlessWindowMask`).
    public static var borderless: NSWindowStyleMask { [] }
}

extension NSAutoresizingMaskOptions {
    /// `NSViewNotSizable`.
    public static var none: NSAutoresizingMaskOptions { [] }
}
