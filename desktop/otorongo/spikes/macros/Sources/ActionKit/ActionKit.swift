// SPDX-License-Identifier: BSD-2-Clause
import Foundation

@attached(member, names: named(_otoActions))
public macro Responder() = #externalMacro(module: "ActionMacros", type: "ResponderMacro")

/// The root of the responder chain, as NSResponder will be in AppKit: the
/// class every `@Responder` class descends from, and natively the owner of
/// the (empty) root of the action table.
open class Responder: NSObject {
    #if !canImport(ObjectiveC)
    @MainActor open class var _otoActions: [Selector: @MainActor (AnyObject, Any?) -> Void] { [:] }
    #endif
}

#if !canImport(ObjectiveC)
/// Native stand-in for SEL: a name.
public struct Selector: Hashable, Sendable, ExpressibleByStringLiteral, CustomStringConvertible {
    public let name: String
    public init(_ name: String) { self.name = name }
    public init(stringLiteral name: String) { self.name = name }
    public var description: String { name }
}

/// What NSApplication.sendAction(_:to:from:) does natively: false when the
/// target has no such action, as Cocoa returns NO.
@MainActor @discardableResult
public func sendAction(_ sel: Selector, to target: Responder, from sender: Any?) -> Bool {
    guard let f = type(of: target)._otoActions[sel] else { return false }
    f(target, sender)
    return true
}
#else
/// The same call on a Mac, through the Objective-C runtime.
@MainActor @discardableResult
public func sendAction(_ sel: Selector, to target: Responder, from sender: Any?) -> Bool {
    guard target.responds(to: sel) else { return false }
    _ = target.perform(sel, with: sender)
    return true
}
#endif
