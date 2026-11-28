// swift-tools-version:6.0
// SPDX-License-Identifier: BSD-2-Clause
import PackageDescription

let package = Package(
    name: "otorongo-devtools",
    products: [
        .executable(name: "otorongo-refcheck", targets: ["refcheck"]),
    ],
    dependencies: [
        .package(path: "../otorongo-coregraphics"),
        .package(path: "../otorongo-appearance"),
    ],
    targets: [
        .target(name: "RefCheckCore", dependencies: [
            .product(name: "CoreGraphics", package: "otorongo-coregraphics"),
            .product(name: "Appearance", package: "otorongo-appearance"),
        ]),
        .executableTarget(name: "refcheck", dependencies: ["RefCheckCore"]),
        .testTarget(name: "RefCheckTests", dependencies: ["RefCheckCore"]),
    ]
)
