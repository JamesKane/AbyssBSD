// SPDX-License-Identifier: BSD-2-Clause
//
// `@Responder` (PHASE3 P3.2, from spike B): every `@IBAction` method of the
// class gets an entry in a generated action table, natively. Where
// Objective-C exists, `@IBAction` already implies `@objc`, the runtime
// dispatches, and the macro writes nothing (the two-SDK shim).
//
// The table is a `class var _otoActions`. Whether it overrides depends on
// whether the class already conforms to `ActionTarget`, which the compiler
// tells both roles through `conformingTo`:
//
//  - not yet (a plain NSObject subclass, or a class with no superclass): the
//    extension role adds the conformance and the table is the root, a plain
//    `class var`;
//  - already (a subclass of NSResponder or of another @Responder class): the
//    table overrides and merges the superclass's, so actions are inherited
//    and may be replaced.
//
// Selectors are spelled as Swift spells them for Objective-C, so one
// `Selector("…")` names the method on both platforms:
//
//     func f(_ sender: Any?)    f:
//     func f(sender: Any?)      fWithSender:
//
// An action takes one parameter, its sender (Swift refuses `@IBAction` with
// any other count off Apple platforms); anything else is a diagnostic.

import SwiftCompilerPlugin
import SwiftSyntax
import SwiftSyntaxBuilder
import SwiftSyntaxMacros

public struct ResponderMacro: MemberMacro, ExtensionMacro {

    public static func expansion(of node: AttributeSyntax, providingMembersOf declaration: some DeclGroupSyntax,
                                 conformingTo protocols: [TypeSyntax],
                                 in context: some MacroExpansionContext) throws -> [DeclSyntax] {
        #if canImport(ObjectiveC)
        return []
        #else
        guard let cls = declaration.as(ClassDeclSyntax.self) else {
            throw MacroExpansionErrorMessage("@Responder applies to a class")
        }
        let name = cls.name.text
        var entries: [String] = []
        for m in declaration.memberBlock.members {
            guard let f = m.decl.as(FunctionDeclSyntax.self), hasAction(f) else { continue }
            let (sel, call) = try selectorAndCall(f)
            entries.append("table[Selector(\"\(sel)\")] = { target, sender in (target as! \(name)).\(call) }")
        }
        // One statement per action: a dictionary literal of this many closures is more
        // than the type checker will take in reasonable time (NSTextView's).
        let body = entries.joined(separator: "\n")
        let isRoot = protocols.contains { $0.trimmedDescription.hasSuffix("ActionTarget") }
        // An open class's table must be open, so an app's subclass can add
        // to it; a public one's public.
        let names = Set(cls.modifiers.map { $0.name.text })
        let access = names.contains("open") ? "open " : names.contains("public") ? "public " : ""
        if isRoot {
            return ["""
            @MainActor \(raw: access)class var _otoActions: [Selector: ActionMethod] {
                var table: [Selector: ActionMethod] = [:]
                \(raw: body)
                return table
            }
            """]
        }
        return ["""
        @MainActor \(raw: access)override class var _otoActions: [Selector: ActionMethod] {
            var table: [Selector: ActionMethod] = super._otoActions
            \(raw: body)
            return table
        }
        """]
        #endif
    }

    public static func expansion(of node: AttributeSyntax, attachedTo declaration: some DeclGroupSyntax,
                                 providingExtensionsOf type: some TypeSyntaxProtocol,
                                 conformingTo protocols: [TypeSyntax],
                                 in context: some MacroExpansionContext) throws -> [ExtensionDeclSyntax] {
        #if canImport(ObjectiveC)
        return []
        #else
        guard !protocols.isEmpty else { return [] }
        let list = protocols.map { $0.trimmedDescription }.joined(separator: ", ")
        return [try ExtensionDeclSyntax("extension \(type.trimmed): \(raw: list) {}")]
        #endif
    }

    /// The Objective-C selector Swift gives `f`, and the call that invokes it
    /// with `sender`.
    static func selectorAndCall(_ f: FunctionDeclSyntax) throws -> (String, String) {
        let base = f.name.text
        let params = Array(f.signature.parameterClause.parameters)
        guard params.count == 1, let p = params.first else {
            throw MacroExpansionErrorMessage(
                "@IBAction \(base) takes \(params.count) parameters; an action takes one, its sender")
        }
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
    }

    static func hasAction(_ f: FunctionDeclSyntax) -> Bool {
        f.attributes.contains { $0.as(AttributeSyntax.self)?.attributeName.trimmedDescription == "IBAction" }
    }
}

@main
struct AppKitMacrosPlugin: CompilerPlugin {
    let providingMacros: [Macro.Type] = [ResponderMacro.self]
}
