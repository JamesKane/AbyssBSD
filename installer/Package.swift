// swift-tools-version:6.2
// SPDX-License-Identifier: BSD-2-Clause
import PackageDescription

// The installer (docs/INSTALLER.md §5): InstallKit holds the plan, the disk
// inventory, the safety check and the step list, with no input or output of
// its own; abyss-install is the root service that gathers the machine's facts
// and runs the steps. The window comes in milestone 2 (I.4e).
let strict: [SwiftSetting] = [
    .strictMemorySafety(), .treatWarning("StrictMemorySafety", as: .error),
    .enableUpcomingFeature("MemberImportVisibility"),
]

let package = Package(
    name: "installer",
    products: [
        .library(name: "InstallKit", targets: ["InstallKit"]),
        .executable(name: "abyss-install", targets: ["abyss-install"]),
    ],
    dependencies: [
        .package(path: "../desktop/otorongo/Packages/otorongo-platform"),
    ],
    targets: [
        .target(name: "InstallKit", swiftSettings: strict),
        .executableTarget(name: "abyss-install", dependencies: [
            "InstallKit", .product(name: "OtoPlatform", package: "otorongo-platform"),
        ], swiftSettings: strict),
        .testTarget(name: "InstallKitTests", dependencies: ["InstallKit"], resources: [.copy("Fixtures")]),
    ]
)
