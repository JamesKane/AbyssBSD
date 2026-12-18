// swift-tools-version:5.9
// SPDX-License-Identifier: BSD-2-Clause
//
// The Phase 3 action-path probe (PHASE3 P3.0b), for the owner to build on a
// Mac with Xcode's toolchain: `swift run ActionProbe`. It proves the
// two-SDK action shim on a plain NSObject controller before AppKit is built
// on it. On a Mac `@Responder` expands to nothing (samples/otorongo-actions)
// and the Objective-C runtime dispatches.
import PackageDescription

let package = Package(
    name: "ActionProbe",
    platforms: [.macOS(.v14)],
    dependencies: [.package(path: "../otorongo-actions")],
    targets: [
        .executableTarget(name: "ActionProbe", dependencies: [
            .product(name: "OtorongoActions", package: "otorongo-actions"),
        ]),
    ]
)
