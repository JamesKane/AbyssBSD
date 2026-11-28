// swift-tools-version:6.0
// SPDX-License-Identifier: BSD-2-Clause
import PackageDescription

let package = Package(
    name: "otorongo-ipc",
    products: [.library(name: "OtoIPC", targets: ["OtoIPC"])],
    dependencies: [
        .package(path: "../otorongo-platform"),
    ],
    targets: [
        .target(name: "OtoIPC", dependencies: [.product(name: "OtoPlatform", package: "otorongo-platform")]),
        .testTarget(name: "OtoIPCTests",
                    dependencies: ["OtoIPC", .product(name: "OtoPlatform", package: "otorongo-platform")],
                    exclude: ["Fixtures"]),
    ]
)
