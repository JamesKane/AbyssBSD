// swift-tools-version:6.2
// SPDX-License-Identifier: BSD-2-Clause
import PackageDescription

// The session's services (ARCHITECTURE §6.1). Phase 3 brings the first:
// `bootstrapd`, the name service, and `otomenu`, which reads any
// application's menus over MenuWire.
let package = Package(
    name: "otorongo-services",
    products: [
        .executable(name: "bootstrapd", targets: ["bootstrapd"]),
        .executable(name: "otomenu", targets: ["otomenu"]),
        .library(name: "BootstrapCore", targets: ["BootstrapCore"]),
    ],
    dependencies: [
        .package(path: "../otorongo-platform"),
        .package(path: "../otorongo-ipc"),
    ],
    targets: [
        // What can be launched and how (PHASE4 S3): `lsd` is built on it.
        .target(name: "LaunchServicesCore"),
        .testTarget(name: "LaunchServicesTests", dependencies: ["LaunchServicesCore"]),
        .target(name: "BootstrapCore", dependencies: [
            .product(name: "OtoPlatform", package: "otorongo-platform"),
            .product(name: "OtoIPC", package: "otorongo-ipc"),
        ]),
        .executableTarget(name: "bootstrapd", dependencies: [
            "BootstrapCore",
            .product(name: "OtoPlatform", package: "otorongo-platform"),
            .product(name: "OtoIPC", package: "otorongo-ipc"),
        ]),
        .executableTarget(name: "otomenu", dependencies: [
            .product(name: "OtoIPC", package: "otorongo-ipc"),
        ]),
        .testTarget(name: "BootstrapTests", dependencies: [
            "BootstrapCore", "bootstrapd", "otomenu",
            .product(name: "OtoPlatform", package: "otorongo-platform"),
            .product(name: "OtoIPC", package: "otorongo-ipc"),
        ]),
    ]
)
