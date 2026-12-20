// swift-tools-version:6.0
// SPDX-License-Identifier: BSD-2-Clause
import PackageDescription

let package = Package(
    name: "otorongo-appearance",
    products: [
        .library(name: "Appearance", type: .dynamic, targets: ["Appearance"]),
        .library(name: "ForeignTheme", targets: ["ForeignTheme"]),
    ],
    dependencies: [
        .package(path: "../otorongo-coregraphics"),
        .package(path: "../otorongo-text"),
    ],
    targets: [
        .target(name: "Appearance", dependencies: [
            .product(name: "CoreGraphics", package: "otorongo-coregraphics"),
            .product(name: "OtoTextKit", package: "otorongo-text"),
        ], resources: [.copy("Themes")]),
        // Xcursor bytes, the asset manifest and icon names for the GTK/Qt/X theme (S6). Pure bytes.
        .target(name: "ForeignTheme"),
        .testTarget(name: "ForeignThemeTests", dependencies: ["ForeignTheme"]),
        .testTarget(name: "AppearanceTests", dependencies: ["Appearance"],
                    swiftSettings: [.unsafeFlags(["-Xfrontend", "-disable-cross-import-overlays"])]),
    ]
)
