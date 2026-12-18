// SPDX-License-Identifier: BSD-2-Clause
//
// The base class of AppKit's attribute values: NSFont, NSColor,
// NSParagraphStyle, NSShadow, NSTextAttachment and the like (spike P5.0a,
// ADR-0003's amendment of 2026-12-02).
//
// Why a base class at all. The toolchain's `NSAttributedString` keeps its
// runs in a CoreFoundation array and compares neighbouring runs' attribute
// dictionaries through CoreFoundation. A class CoreFoundation has no type
// for halts the process there (an illegal instruction) when two *different*
// instances meet, equal or not, on both Linux 6.3 and FreeBSD 6.4. A Swift
// class whose base is `NSDate` has a CoreFoundation type, and the stock
// array then honours its `isEqual` and `hash` (spike probes `datebase` and
// `datebasen`). So these values derive from an `NSDate` that is never used
// as a date.
//
// What shows: `NSFont is NSDate` is true, and a font answers `timeIntervalSince…`.
// Nothing here is API. An application's own value class has no such base and
// still crashes the run array when two instances meet; the spike report
// records that limit.
//
// A subclass must restate the two `required` initialisers NSDate has (Swift
// requires it of any subclass with a designated initialiser of its own):
//
//     public required init(timeIntervalSinceReferenceDate ti: TimeInterval) { fatalError("not a date") }
//     public required init?(coder: NSCoder) { fatalError("not coded") }

import Foundation

open class OtoAttributeValue: NSDate, @unchecked Sendable {
    public init() { super.init(timeIntervalSinceReferenceDate: 0) }

    public required init(timeIntervalSinceReferenceDate ti: TimeInterval) {
        super.init(timeIntervalSinceReferenceDate: 0)
    }

    public required init?(coder: NSCoder) { fatalError("an attribute value is not coded as a date") }

    /// Foundation copies the attribute values it is given (for `init(string:attributes:)`
    /// and the like), and `NSDate`'s copy is a plain `NSDate`, which would turn
    /// a font into a date. A value is immutable, so it is its own copy; a
    /// mutable subclass (a mutable paragraph style) overrides this to make a
    /// snapshot of its own class.
    open override func copy(with zone: NSZone? = nil) -> Any { self }

    /// Not a date: a subclass says what it is.
    open override var description: String { String(describing: type(of: self)) }
}
