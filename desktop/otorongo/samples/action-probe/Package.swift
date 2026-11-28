// swift-tools-version:5.9
// SPDX-License-Identifier: BSD-2-Clause
//
// The Phase 3 action-path probe (PHASE3 P3.0b), for the owner to build on a
// Mac with Xcode's toolchain: `swift run ActionProbe`. It proves the
// two-SDK action shim on a plain NSObject controller before AppKit is built
// on it. On a Mac `@Responder` expands to nothing and the Objective-C
// runtime dispatches.
import PackageDescription
import CompilerPluginSupport

let package = Package(
    name: "ActionProbe",
    platforms: [.macOS(.v14)],
    dependencies: [
        .package(url: "https://github.com/swiftlang/swift-syntax.git", "509.0.0"..<"700.0.0"),
    ],
    targets: [
        .macro(name: "ResponderMacros", dependencies: [
            .product(name: "SwiftSyntaxMacros", package: "swift-syntax"),
            .product(name: "SwiftCompilerPlugin", package: "swift-syntax"),
        ]),
        .target(name: "OtorongoActions", dependencies: ["ResponderMacros"]),
        .executableTarget(name: "ActionProbe", dependencies: ["OtorongoActions"]),
    ]
)
