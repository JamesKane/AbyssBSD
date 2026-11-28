// swift-tools-version:6.0
// SPDX-License-Identifier: BSD-2-Clause
import PackageDescription

let package = Package(
    name: "otorongo-text",
    products: [.library(name: "OtoText", targets: ["OtoText"])],
    dependencies: [
        .package(path: "../otorongo-coregraphics"),
    ],
    targets: [
        .target(name: "OtoText", dependencies: [.product(name: "CoreGraphics", package: "otorongo-coregraphics")]),
        .testTarget(name: "OtoTextTests", dependencies: ["OtoText"]),
    ]
)
