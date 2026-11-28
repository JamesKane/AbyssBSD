// SPDX-License-Identifier: BSD-2-Clause
//
// The `@Responder` macro's implementation arrives with P3.2 (from spike B).

import SwiftCompilerPlugin
import SwiftSyntaxMacros

@main
struct AppKitMacrosPlugin: CompilerPlugin {
    let providingMacros: [Macro.Type] = []
}
