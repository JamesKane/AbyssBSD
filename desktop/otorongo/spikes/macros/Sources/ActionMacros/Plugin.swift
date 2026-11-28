// SPDX-License-Identifier: BSD-2-Clause
import SwiftCompilerPlugin
import SwiftSyntax
import SwiftSyntaxBuilder
import SwiftSyntaxMacros

/// `@Responder` on a class: every method marked `@IBAction` gets an entry in a
/// generated `static let _otoActions` table, natively. On Apple platforms
/// `@IBAction` already implies `@objc` (spike c), so the ObjC runtime does the
/// dispatch and the table is unused.
public struct ResponderMacro: MemberMacro {

    public static func expansion(of node: AttributeSyntax, providingMembersOf declaration: some DeclGroupSyntax,
                                 conformingTo protocols: [TypeSyntax],
                                 in context: some MacroExpansionContext) throws -> [DeclSyntax] {
        guard let cls = declaration.as(ClassDeclSyntax.self) else { return [] }
        let name = cls.name.text
        var entries: [String] = []
        for m in declaration.memberBlock.members {
            guard let f = m.decl.as(FunctionDeclSyntax.self), hasAction(f) else { continue }
            let base = f.name.text
            let params = f.signature.parameterClause.parameters
            let sel = base + params.map { p in
                let label = p.firstName.text == "_" ? "" : p.firstName.text
                return label + ":"
            }.joined()
            entries.append("Selector(\"\(sel)\"): { target, sender in (target as! \(name)).\(base)(\(params.count == 1 ? "sender" : "")) }")
        }
        let body = entries.isEmpty ? "[:]" : "[\n" + entries.joined(separator: ",\n") + "\n]"
        return ["@MainActor static let _otoActions: [Selector: @MainActor (AnyObject, Any?) -> Void] = \(raw: body)"]
    }

    static func hasAction(_ f: FunctionDeclSyntax) -> Bool {
        f.attributes.contains { $0.as(AttributeSyntax.self)?.attributeName.trimmedDescription == "IBAction" }
    }
}

@main
struct Plugin: CompilerPlugin {
    let providingMacros: [Macro.Type] = [ResponderMacro.self]
}
