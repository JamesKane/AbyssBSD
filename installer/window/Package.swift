// swift-tools-version:6.2
// SPDX-License-Identifier: BSD-2-Clause
import PackageDescription

// The installer's window (docs/system/installer.md §4.6): Jaguar's Installer on
// Otorongo's AppKit. A package of its own, so abyss-install (../) builds
// without AppKit and its macros. InstallerCore is the window and its model;
// Installer the application; installer-scene draws a step into a PNG for the
// reference check (refcheck/).
let oto = "../../desktop/otorongo/Packages"
let strict: [SwiftSetting] = [
    .strictMemorySafety(), .treatWarning("StrictMemorySafety", as: .error),
    .unsafeFlags(["-Xfrontend", "-disable-cross-import-overlays"]),
]
let kits: [Target.Dependency] = [
    .product(name: "InstallKit", package: "installer"),
    .product(name: "OtoAppKit", package: "otorongo-appkit"),
    .product(name: "CoreGraphics", package: "otorongo-coregraphics"),
    .product(name: "OtoTextKit", package: "otorongo-text"),
    .product(name: "Appearance", package: "otorongo-appearance"),
    .product(name: "OtoPlatform", package: "otorongo-platform"),
    .product(name: "OtoIPC", package: "otorongo-ipc"),
]

let package = Package(
    name: "installer-window",
    products: [
        .executable(name: "Installer", targets: ["Installer"]),
        .executable(name: "installer-scene", targets: ["installer-scene"]),
    ],
    dependencies: [
        .package(path: ".."),
        .package(path: "\(oto)/otorongo-appkit"),
        .package(path: "\(oto)/otorongo-coregraphics"),
        .package(path: "\(oto)/otorongo-text"),
        .package(path: "\(oto)/otorongo-appearance"),
        .package(path: "\(oto)/otorongo-platform"),
        .package(path: "\(oto)/otorongo-ipc"),
    ],
    targets: [
        // crypt(3), in libcrypt on FreeBSD and Linux alike.
        .target(name: "CInstallerCrypt", linkerSettings: [.linkedLibrary("crypt")]),
        .target(name: "InstallerCore", dependencies: ["CInstallerCrypt"] + kits, swiftSettings: strict),
        .executableTarget(name: "Installer", dependencies: ["InstallerCore"] + kits, swiftSettings: strict),
        .executableTarget(name: "installer-scene", dependencies: ["InstallerCore"] + kits, swiftSettings: strict),
        .testTarget(name: "InstallerCoreTests", dependencies: ["InstallerCore"] + kits,
                    swiftSettings: [.unsafeFlags(["-Xfrontend", "-disable-cross-import-overlays"])]),
    ]
)
