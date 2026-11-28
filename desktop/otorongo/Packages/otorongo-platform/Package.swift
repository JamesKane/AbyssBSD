// swift-tools-version:6.0
// SPDX-License-Identifier: BSD-2-Clause
import PackageDescription

let package = Package(
    name: "otorongo-platform",
    products: [.library(name: "OtoPlatform", targets: ["OtoPlatform"])],
    dependencies: [
    ],
    targets: [
        .target(name: "OtoPlatform", dependencies: []),
        .testTarget(name: "OtoPlatformTests", dependencies: ["OtoPlatform"]),
    ]
)
