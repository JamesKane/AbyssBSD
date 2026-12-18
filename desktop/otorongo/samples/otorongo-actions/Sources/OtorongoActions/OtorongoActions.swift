// SPDX-License-Identifier: BSD-2-Clause
//
// The one declaration a Mac build of an Otorongo-shaped app needs: the
// `@Responder` macro, which expands to nothing where Objective-C exists.

@attached(member, names: named(_otoActions))
public macro Responder() = #externalMacro(module: "ResponderMacros", type: "ResponderMacro")
