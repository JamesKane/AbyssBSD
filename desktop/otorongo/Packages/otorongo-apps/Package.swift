// swift-tools-version:6.2
// SPDX-License-Identifier: BSD-2-Clause
import PackageDescription

// The applications: TextEdit now (PHASE5 T4); Terminal, Preview and Activity
// Monitor follow. An application is a kit client, like any other: it depends
// on the kits and never on the shell, the services or the WindowServer
// (ADR-0007). Each has a `...Core` library, with its documents, windows and
// menus, so that its tests need no process of their own.
let package = Package(
    name: "otorongo-apps",
    products: [
        .executable(name: "TextEdit", targets: ["TextEdit"]),
        .library(name: "TextEditCore", targets: ["TextEditCore"]),
        .executable(name: "oto-texteditscene", targets: ["oto-texteditscene"]),
    ],
    dependencies: [
        .package(path: "../otorongo-appkit"),
        .package(path: "../otorongo-text"),
    ],
    targets: [
        .target(name: "TextEditCore", dependencies: [
            .product(name: "AppKit", package: "otorongo-appkit"),
            .product(name: "OtoRTF", package: "otorongo-text"),
        ], swiftSettings: [.strictMemorySafety(), .treatWarning("StrictMemorySafety", as: .error)]),
        .executableTarget(name: "TextEdit", dependencies: [
            "TextEditCore", .product(name: "AppKit", package: "otorongo-appkit"),
        ], swiftSettings: [.strictMemorySafety(), .treatWarning("StrictMemorySafety", as: .error),
                           .unsafeFlags(["-Xfrontend", "-disable-cross-import-overlays"])]),
        // TextEdit's window as a picture, for the reference check (PHASE5 T4).
        .executableTarget(name: "oto-texteditscene", dependencies: [
            "TextEditCore", .product(name: "AppKit", package: "otorongo-appkit"),
        ], swiftSettings: [.strictMemorySafety(), .treatWarning("StrictMemorySafety", as: .error),
                           .unsafeFlags(["-Xfrontend", "-disable-cross-import-overlays"])]),
        .testTarget(name: "TextEditCoreTests", dependencies: [
            "TextEditCore", .product(name: "AppKit", package: "otorongo-appkit"),
            .product(name: "OtoUndo", package: "otorongo-text"),
        ], swiftSettings: [.unsafeFlags(["-Xfrontend", "-disable-cross-import-overlays"])]),
    ]
)
