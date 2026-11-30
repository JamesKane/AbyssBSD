// swift-tools-version:6.2
// SPDX-License-Identifier: BSD-2-Clause
import PackageDescription

// The shell: loginwindow now; SystemUIServer, the Dock and Finder from
// Phase 4. It talks to the WindowServer as a process and through sockets,
// and never links it (ARCHITECTURE §6).
let package = Package(
    name: "otorongo-shell",
    products: [
        .executable(name: "loginwindow", targets: ["loginwindow"]),
        .executable(name: "SystemUIServer", targets: ["SystemUIServer"]),
        .library(name: "LoginWindowCore", targets: ["LoginWindowCore"]),
    ],
    dependencies: [
        .package(path: "../otorongo-platform"),
        .package(path: "../otorongo-ipc"),
        .package(path: "../otorongo-appkit"),
        .package(path: "../otorongo-appearance"),
        .package(path: "../otorongo-text"),
    ],
    targets: [
        // The menu bar's logic: SystemUIServer's, apart from what it draws.
        .target(name: "MenuBarCore", dependencies: [
            .product(name: "AppKit", package: "otorongo-appkit"),
            .product(name: "WaylandClient", package: "otorongo-appkit"),
            .product(name: "Appearance", package: "otorongo-appearance"),
            .product(name: "OtoText", package: "otorongo-text"),
            .product(name: "OtoPlatform", package: "otorongo-platform"),
            .product(name: "OtoIPC", package: "otorongo-ipc"),
        ]),
        .executableTarget(name: "SystemUIServer", dependencies: [
            "MenuBarCore", .product(name: "AppKit", package: "otorongo-appkit"),
            .product(name: "WaylandClient", package: "otorongo-appkit"),
            .product(name: "OtoIPC", package: "otorongo-ipc"),
        ]),
        .testTarget(name: "MenuBarCoreTests", dependencies: [
            "MenuBarCore", .product(name: "AppKit", package: "otorongo-appkit"),
            .product(name: "WaylandClient", package: "otorongo-appkit"),
            .product(name: "OtoIPC", package: "otorongo-ipc"),
        ],
                    swiftSettings: [.unsafeFlags(["-Xfrontend", "-disable-cross-import-overlays"])]),
        .target(name: "LoginWindowCore", dependencies: [
            .product(name: "OtoPlatform", package: "otorongo-platform"),
            .product(name: "OtoIPC", package: "otorongo-ipc"),
        ]),
        .executableTarget(name: "loginwindow", dependencies: [
            "LoginWindowCore", .product(name: "OtoIPC", package: "otorongo-ipc"),
        ]),
        // A stand-in WindowServer for the tests: it listens where it is told
        // to, as the real one will, and nothing more.
        .executableTarget(name: "FakeWindowServer"),
        // A stand-in bootstrapd: listens where it is told and reports grants.
        .executableTarget(name: "FakeBootstrapd", dependencies: [
            .product(name: "OtoIPC", package: "otorongo-ipc"),
        ]),
        .testTarget(name: "LoginWindowCoreTests", dependencies: [
            "LoginWindowCore", "FakeWindowServer", "FakeBootstrapd",
            .product(name: "OtoPlatform", package: "otorongo-platform"),
            .product(name: "OtoIPC", package: "otorongo-ipc"),
        ]),
    ]
)
