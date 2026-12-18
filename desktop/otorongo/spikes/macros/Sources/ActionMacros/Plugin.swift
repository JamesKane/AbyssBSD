// SPDX-License-Identifier: BSD-2-Clause
import SwiftCompilerPlugin
import SwiftSyntax
import SwiftSyntaxBuilder
import SwiftSyntaxMacros

/// `@Responder` on a class: every method marked `@IBAction` gets an entry in a
/// generated `_otoActions` table, natively. On Apple platforms `@IBAction`
/// already implies `@objc` (spike c), so the ObjC runtime does the dispatch
/// and no table is generated.
///
/// The table is an `override class var` that merges the superclass's, so a
/// subclass of a responder inherits its actions and may add or replace them
/// (a `static let` per class did neither: a subclass could not even declare
/// its own). The root of the chain is ActionKit's `Responder`, as
/// NSResponder will be in AppKit.
///
/// Selectors are spelled as Swift spells them for Objective-C, so the same
/// `Selector("…")` names the method on both platforms:
///
///     func f()                  f       (Apple platforms only: Swift
///                                        wants a sender elsewhere)
///     func f(_ sender: Any?)    f:
///     func f(sender: Any?)      fWithSender:
///
/// An action takes at most one parameter, its sender; anything else is
/// refused with a diagnostic rather than called wrongly.
public struct ResponderMacro: MemberMacro {

    public static func expansion(of node: AttributeSyntax, providingMembersOf declaration: some DeclGroupSyntax,
                                 conformingTo protocols: [TypeSyntax],
                                 in context: some MacroExpansionContext) throws -> [DeclSyntax] {
        guard let cls = declaration.as(ClassDeclSyntax.self) else {
            throw MacroExpansionErrorMessage("@Responder applies to a class")
        }
        let name = cls.name.text
        var entries: [String] = []
        for m in declaration.memberBlock.members {
            guard let f = m.decl.as(FunctionDeclSyntax.self), hasAction(f) else { continue }
            let (sel, call) = try selectorAndCall(f)
            entries.append("Selector(\"\(sel)\"): { target, sender in (target as! \(name)).\(call) }")
        }
        let table = entries.isEmpty ? "[:]" : "[\n" + entries.joined(separator: ",\n") + "\n]"
        return ["""
        #if !canImport(ObjectiveC)
        @MainActor override class var _otoActions: [Selector: @MainActor (AnyObject, Any?) -> Void] {
            super._otoActions.merging(\(raw: table)) { _, mine in mine }
        }
        #endif
        """]
    }

    /// The Objective-C selector Swift gives `f`, and the call that invokes it
    /// with `sender`.
    static func selectorAndCall(_ f: FunctionDeclSyntax) throws -> (String, String) {
        let base = f.name.text
        let params = Array(f.signature.parameterClause.parameters)
        switch params.count {
        case 0:
            return (base, "\(base)()")
        case 1:
            let p = params[0]
            let label = p.firstName.text
            let type = p.type.trimmedDescription
            let arg: String
            switch type {
            case "Any?": arg = "sender"
            case "Any": arg = "sender as Any"
            default:
                arg = type.hasSuffix("?") ? "sender as? \(type.dropLast())" : "sender as! \(type)"
            }
            if label == "_" { return (base + ":", "\(base)(\(arg))") }
            let cap = label.prefix(1).uppercased() + label.dropFirst()
            return (base + "With" + cap + ":", "\(base)(\(label): \(arg))")
        default:
            throw MacroExpansionErrorMessage(
                "@IBAction \(base) takes \(params.count) parameters; an action takes at most one, its sender")
        }
    }

    static func hasAction(_ f: FunctionDeclSyntax) -> Bool {
        f.attributes.contains { $0.as(AttributeSyntax.self)?.attributeName.trimmedDescription == "IBAction" }
    }
}

@main
struct Plugin: CompilerPlugin {
    let providingMacros: [Macro.Type] = [ResponderMacro.self]
}
