// swift-tools-version:6.0
// SPDX-License-Identifier: BSD-2-Clause
import PackageDescription

let package = Package(
    name: "otorongo-coregraphics",
    products: [.library(name: "CoreGraphics", targets: ["CoreGraphics"])],
    dependencies: [
        .package(path: "../otorongo-platform"),
    ],
    targets: [
        .target(name: "CoreGraphics", dependencies: [.product(name: "OtoPlatform", package: "otorongo-platform")], swiftSettings: [.unsafeFlags(["-enable-library-evolution"])]),
        .testTarget(name: "CoreGraphicsTests", dependencies: ["CoreGraphics"]),
    ]
)
