// swift-tools-version:6.0
// SPDX-License-Identifier: BSD-2-Clause
import PackageDescription

// RefCheckCore draws through the PartRendering and TextRendering protocols,
// so its comparison engine depends only on CoreGraphics. The executable
// conforms them over Appearance and OtoText (Sources/refcheck/Renderers.swift).
let package = Package(
    name: "otorongo-devtools",
    products: [
        .executable(name: "otorongo-refcheck", targets: ["refcheck"]),
        .executable(name: "svg2dl", targets: ["svg2dl"]),
        .executable(name: "otorongo-bundle", targets: ["otorongo-bundle"]),
        // defaults(1): preference domains, ~/.config/<domain>.plist (ADR-0006).
        .executable(name: "defaults", targets: ["defaults"]),
        .executable(name: "otorongo-foreign", targets: ["otorongo-foreign"]),
        // `swift package otorongo-bundle --product Foo --identifier org.example.Foo`
        .plugin(name: "OtorongoBundlePlugin", targets: ["OtorongoBundlePlugin"]),
    ],
    dependencies: [
        .package(path: "../otorongo-coregraphics"),
        .package(path: "../otorongo-text"),
        .package(path: "../otorongo-appearance"),
    ],
    targets: [
        .target(name: "RefCheckCore", dependencies: [
            .product(name: "CoreGraphics", package: "otorongo-coregraphics"),
        ]),
        .executableTarget(name: "refcheck", dependencies: [
            "RefCheckCore",
            .product(name: "Appearance", package: "otorongo-appearance"),
            .product(name: "OtoTextKit", package: "otorongo-text"),
        ]),
        // SVG artwork into draw lists, at build time (icons).
        .target(name: "SVGImport", dependencies: [
            .product(name: "CoreGraphics", package: "otorongo-coregraphics"),
        ]),
        .executableTarget(name: "svg2dl", dependencies: ["SVGImport"]),
        // Application bundles from SwiftPM products (PHASE3 P3.8).
        .target(name: "BundleCore"),
        .executableTarget(name: "otorongo-bundle", dependencies: ["BundleCore"]),
        .plugin(name: "OtorongoBundlePlugin",
                capability: .command(intent: .custom(verb: "otorongo-bundle",
                                                     description: "Build an executable product and make its .app bundle"),
                                     permissions: [.writeToPackageDirectory(reason: "Writes Name.app next to the package")]),
                dependencies: ["otorongo-bundle"]),
        .target(name: "DefaultsCore"),
        .executableTarget(name: "defaults", dependencies: ["DefaultsCore"]),
        // The GTK theme images, icon theme and Xcursor theme from Aqua's parts (S6).
        .executableTarget(name: "otorongo-foreign", dependencies: [
            .product(name: "CoreGraphics", package: "otorongo-coregraphics"),
            .product(name: "Appearance", package: "otorongo-appearance"),
            .product(name: "ForeignTheme", package: "otorongo-appearance"),
        ]),
        .testTarget(name: "SVGImportTests", dependencies: ["SVGImport"]),
        .testTarget(name: "BundleTests", dependencies: ["BundleCore"]),
        .testTarget(name: "DefaultsTests", dependencies: ["DefaultsCore"]),
        .testTarget(name: "RefCheckTests", dependencies: ["RefCheckCore"],
                    swiftSettings: [.unsafeFlags(["-Xfrontend", "-disable-cross-import-overlays"])]),
    ]
)
