// swift-tools-version:6.2
// SPDX-License-Identifier: BSD-2-Clause
import PackageDescription

// Tests only (ARCHITECTURE §6.1): AppKit apps under a headless WindowServer,
// each run as a process, driven with virtual input and checked on the
// WindowServer's capture. No kit depends on this package, and it depends on
// the WindowServer only through its built binaries.
let package = Package(
    name: "otorongo-integration",
    dependencies: [
        .package(path: "../otorongo-appkit"),
        .package(path: "../otorongo-ipc"),
    ],
    targets: [
        // An AppKit app the tests run: one window with a view that reports
        // what reaches it on standard output.
        .executableTarget(name: "IntegrationApp", dependencies: [
            .product(name: "AppKit", package: "otorongo-appkit"),
            .product(name: "WaylandClient", package: "otorongo-appkit"),
        ], swiftSettings: [.unsafeFlags(["-Xfrontend", "-disable-cross-import-overlays"])]),
        // OtoIPC: the tests' stand-in menu bar talks MenuWire to the apps.
        .testTarget(name: "IntegrationTests", dependencies: [
            "IntegrationApp", .product(name: "OtoIPC", package: "otorongo-ipc"),
        ]),
    ]
)
