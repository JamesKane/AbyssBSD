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
        .package(path: "../otorongo-appearance"),
        .package(path: "../otorongo-coregraphics"),
        .package(path: "../otorongo-platform"),
        .package(path: "../otorongo-services"),
        .package(path: "../otorongo-text"),
    ],
    targets: [
        // An AppKit app the tests run: one window with a view that reports
        // what reaches it on standard output.
        .executableTarget(name: "IntegrationApp", dependencies: [
            .product(name: "OtoAppKit", package: "otorongo-appkit"),
            .product(name: "CoreGraphics", package: "otorongo-coregraphics"),
            .product(name: "OtoTextKit", package: "otorongo-text"),
            .product(name: "Appearance", package: "otorongo-appearance"),
            .product(name: "OtoPlatform", package: "otorongo-platform"),
            .product(name: "OtoIPC", package: "otorongo-ipc"),
        ], swiftSettings: [.strictMemorySafety(), .treatWarning("StrictMemorySafety", as: .error), .unsafeFlags(["-Xfrontend", "-disable-cross-import-overlays"])]),
        // Real AppKit windows for the live reference checks (PHASE3 P3.10),
        // placed and captured by the WindowServer's `oto-livescene --app`.
        .executableTarget(name: "RefCheckApp", dependencies: [
            .product(name: "OtoAppKit", package: "otorongo-appkit"),
            .product(name: "Appearance", package: "otorongo-appearance"),
            .product(name: "CoreGraphics", package: "otorongo-coregraphics"),
            .product(name: "OtoTextKit", package: "otorongo-text"),
            .product(name: "OtoPlatform", package: "otorongo-platform"),
            .product(name: "OtoIPC", package: "otorongo-ipc"),
        ], swiftSettings: [.strictMemorySafety(), .treatWarning("StrictMemorySafety", as: .error), .unsafeFlags(["-Xfrontend", "-disable-cross-import-overlays"])]),
        // OtoIPC: the tests' stand-in menu bar talks MenuWire to the apps;
        // CoreGraphics: to read `oto-livescene`'s PNG captures.
        .testTarget(name: "IntegrationTests", dependencies: [
            "IntegrationApp", "RefCheckApp",
            .product(name: "OtoIPC", package: "otorongo-ipc"),
            .product(name: "CoreGraphics", package: "otorongo-coregraphics"),
            .product(name: "PasteboardCore", package: "otorongo-services"),
            .product(name: "OtoPlatform", package: "otorongo-platform"),
        ], swiftSettings: [.unsafeFlags(["-Xfrontend", "-disable-cross-import-overlays"])]),
    ]
)
