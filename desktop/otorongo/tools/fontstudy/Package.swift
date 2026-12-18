// swift-tools-version:6.0
// SPDX-License-Identifier: BSD-2-Clause
// PHASE1 P1.10: a throwaway measuring tool for the system-font choice.
import PackageDescription

let package = Package(
    name: "fontstudy",
    dependencies: [
        .package(path: "../../Packages/otorongo-text"),
        .package(path: "../../Packages/otorongo-coregraphics"),
    ],
    targets: [
        .executableTarget(name: "fontstudy", dependencies: [
            .product(name: "OtoText", package: "otorongo-text"),
            .product(name: "CoreGraphics", package: "otorongo-coregraphics"),
        ]),
    ]
)
