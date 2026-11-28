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
        .library(name: "LoginWindowCore", targets: ["LoginWindowCore"]),
    ],
    dependencies: [
        .package(path: "../otorongo-platform"),
        .package(path: "../otorongo-ipc"),
    ],
    targets: [
        .target(name: "LoginWindowCore", dependencies: [
            .product(name: "OtoPlatform", package: "otorongo-platform"),
            .product(name: "OtoIPC", package: "otorongo-ipc"),
        ]),
        .executableTarget(name: "loginwindow", dependencies: ["LoginWindowCore"]),
        // A stand-in WindowServer for the tests: it listens where it is told
        // to, as the real one will, and nothing more.
        .executableTarget(name: "FakeWindowServer"),
        .testTarget(name: "LoginWindowCoreTests", dependencies: [
            "LoginWindowCore", "FakeWindowServer",
            .product(name: "OtoPlatform", package: "otorongo-platform"),
            .product(name: "OtoIPC", package: "otorongo-ipc"),
        ]),
    ]
)
