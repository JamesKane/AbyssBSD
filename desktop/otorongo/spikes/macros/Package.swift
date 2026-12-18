// swift-tools-version:6.0
// SPDX-License-Identifier: BSD-2-Clause
// Phase 0 spike (b): do swift-syntax macros (and swift-testing) work on the
// FreeBSD toolchain, and can a macro give action methods one spelling that
// works natively (no ObjC) and on a Mac (@objc)?
import PackageDescription
import CompilerPluginSupport

let package = Package(
    name: "MacroProbe",
    platforms: [.macOS(.v13)],
    dependencies: [
        .package(url: "https://github.com/swiftlang/swift-syntax.git", "602.0.0"..<"700.0.0"),
    ],
    targets: [
        .macro(name: "ActionMacros", dependencies: [
            .product(name: "SwiftSyntaxMacros", package: "swift-syntax"),
            .product(name: "SwiftCompilerPlugin", package: "swift-syntax"),
        ]),
        .target(name: "ActionKit", dependencies: ["ActionMacros"]),
        .executableTarget(name: "MacroProbe", dependencies: ["ActionKit"]),
        .testTarget(name: "MacroProbeTests", dependencies: ["ActionKit"]),
    ]
)
