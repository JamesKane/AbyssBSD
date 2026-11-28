// SPDX-License-Identifier: BSD-2-Clause
import Foundation

@attached(member, names: named(_otoActions))
public macro Responder() = #externalMacro(module: "ActionMacros", type: "ResponderMacro")

#if !canImport(ObjectiveC)
/// Native stand-in for SEL: a name.
public struct Selector: Hashable, Sendable, ExpressibleByStringLiteral, CustomStringConvertible {
    public let name: String
    public init(_ name: String) { self.name = name }
    public init(stringLiteral name: String) { self.name = name }
    public var description: String { name }
}

@MainActor public protocol ActionTable: AnyObject {
    static var _otoActions: [Selector: @MainActor (AnyObject, Any?) -> Void] { get }
}

/// What NSApplication.sendAction(_:to:from:) does natively.
@MainActor @discardableResult
public func sendAction(_ sel: Selector, to target: AnyObject, from sender: Any?) -> Bool {
    guard let t = type(of: target) as? ActionTable.Type, let f = t._otoActions[sel] else { return false }
    f(target, sender); return true
}
#endif
