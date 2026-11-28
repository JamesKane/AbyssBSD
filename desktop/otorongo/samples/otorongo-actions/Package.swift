// swift-tools-version:5.9
// SPDX-License-Identifier: BSD-2-Clause
//
// The one piece of the two-SDK shim a Mac build needs (ADR-0003, PHASE3
// P3.0b): the `@Responder` macro, which expands to nothing where Objective-C
// exists. Otorongo's AppKit provides `@Responder` itself, so only Apple
// builds depend on this package (samples/action-probe, otorongo-samples).
import PackageDescription
import CompilerPluginSupport

let package = Package(
    name: "otorongo-actions",
    platforms: [.macOS(.v14)],
    products: [.library(name: "OtorongoActions", targets: ["OtorongoActions"])],
    dependencies: [
        .package(url: "https://github.com/swiftlang/swift-syntax.git", "509.0.0"..<"700.0.0"),
    ],
    targets: [
        .macro(name: "ResponderMacros", dependencies: [
            .product(name: "SwiftSyntaxMacros", package: "swift-syntax"),
            .product(name: "SwiftCompilerPlugin", package: "swift-syntax"),
        ]),
        .target(name: "OtorongoActions", dependencies: ["ResponderMacros"]),
    ]
)
