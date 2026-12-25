// swift-tools-version:6.2
// SPDX-License-Identifier: BSD-2-Clause
import PackageDescription

// The installer (docs/system/installer.md §4): InstallKit holds the plan, the disk
// inventory, the safety check and the step list, with no input or output of
// its own; abyss-install is the root service that gathers the machine's facts
// and runs the steps, from a plan file or from its socket (--serve). The
// window comes with I.4e1 (§4.6).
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
        .package(path: "../desktop/otorongo/Packages/otorongo-ipc"),
    ],
    targets: [
        .target(name: "InstallKit", swiftSettings: strict),
        .executableTarget(name: "abyss-install", dependencies: [
            "InstallKit", .product(name: "OtoPlatform", package: "otorongo-platform"),
            .product(name: "OtoIPC", package: "otorongo-ipc"),
        ], swiftSettings: strict),
        .testTarget(name: "InstallKitTests", dependencies: ["InstallKit"], resources: [.copy("Fixtures")]),
    ]
)
