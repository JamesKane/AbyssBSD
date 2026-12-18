// SPDX-License-Identifier: BSD-2-Clause
//
// OtoRuntime: `Selector` and action tables (PHASE3 P3.2,
// docs/spikes/selector-decision.md). Natively there is no Objective-C
// runtime, so a selector is a name and a class's actions are a table the
// `@Responder` macro writes from its `@IBAction` methods. Under Objective-C
// interop (Phase 8) none of this exists: `Selector` is the real `SEL`.

import Foundation

#if !canImport(ObjectiveC)

/// A method's Objective-C name, as Swift spells it (`convert:`,
/// `revertWithSender:`). Natively a value holding the name.
public struct Selector: Hashable, Sendable, ExpressibleByStringLiteral, CustomStringConvertible {
    public let name: String
    public init(_ name: String) { self.name = name }
    public init(stringLiteral name: String) { self.name = name }
    public var description: String { name }
}

/// An action: called with the target and the sender.
public typealias ActionMethod = @MainActor (AnyObject, Any?) -> Void

/// A class whose `@IBAction` methods can be reached by selector. `@Responder`
/// adds the conformance and writes `_otoActions`; `NSResponder` is one.
public protocol ActionTarget: AnyObject {
    /// The class's actions, its superclass's included.
    @MainActor static var _otoActions: [Selector: ActionMethod] { get }
}

/// Writes a class's action table from its `@IBAction` methods (natively);
/// nothing where Objective-C exists.
@attached(member, conformances: ActionTarget, names: named(_otoActions))
@attached(extension, conformances: ActionTarget)
public macro Responder() = #externalMacro(module: "AppKitMacros", type: "ResponderMacro")

extension NSObject {
    /// Whether this object has the action `aSelector` (Cocoa's
    /// `respondsToSelector:`, which every NSObject answers). Natively only
    /// actions are reachable by selector; and since a method in an
    /// extension can't be overridden in Swift, this one can't be either.
    @MainActor public func responds(to aSelector: Selector) -> Bool { Actions.responds(self, to: aSelector) }
}

/// Action lookup, cached per class: a generated table is built on every
/// call to `_otoActions`, so it is read once per class and kept.
@MainActor
public enum Actions {
    private static var tables: [ObjectIdentifier: [Selector: ActionMethod]] = [:]

    /// `target`'s action named `selector`, if it has one.
    public static func method(_ selector: Selector, of target: AnyObject) -> ActionMethod? {
        guard let t = target as? any ActionTarget else { return nil }
        let cls = type(of: t)
        let key = ObjectIdentifier(cls)
        if let table = tables[key] { return table[selector] }
        let table = cls._otoActions
        tables[key] = table
        return table[selector]
    }

    /// Whether `target` has the action `selector` (Cocoa's
    /// `respondsToSelector:` for actions).
    public static func responds(_ target: AnyObject, to selector: Selector) -> Bool {
        method(selector, of: target) != nil
    }

    /// What sending an action to a given target did.
    public enum Delivery: Equatable, Sendable {
        case performed
        /// The target has no such action. Cocoa raises "unrecognized
        /// selector" here; `send` traps the same way.
        case unrecognized
    }

    /// Call `target`'s action `selector` with `sender` if it has one, and
    /// say which happened. Never traps: the responder chain's search, and
    /// tests of the trapping path, use this.
    public static func deliver(_ selector: Selector, to target: AnyObject, from sender: Any?) -> Delivery {
        guard let m = method(selector, of: target) else { return .unrecognized }
        m(target, sender)
        return .performed
    }

    /// Call `target`'s action `selector` with `sender`, as Cocoa does with an
    /// explicit target: a target without the action is a programming error,
    /// and Cocoa raises "unrecognized selector sent to instance" (checked on
    /// a Mac, macOS 27.2: `sendAction:to:from:` with an explicit target does
    /// not ask `respondsToSelector:` first). Only a nil target searches the
    /// responder chain and may come back empty (AppKit's `sendAction`).
    public static func send(_ selector: Selector, to target: AnyObject, from sender: Any?) {
        if deliver(selector, to: target, from: sender) == .unrecognized {
            fatalError("unrecognized selector \(selector) sent to \(type(of: target))")
        }
    }
}

#endif
