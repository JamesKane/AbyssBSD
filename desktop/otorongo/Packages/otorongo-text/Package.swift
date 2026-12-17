// swift-tools-version:6.2
// SPDX-License-Identifier: BSD-2-Clause
import PackageDescription

let package = Package(
    name: "otorongo-text",
    products: [
        .library(name: "OtoText", targets: ["OtoText"]),
        .library(name: "OtoTextModel", targets: ["OtoTextModel"]),
        .library(name: "OtoUndo", targets: ["OtoUndo"]),
        .library(name: "OtoAttributeValue", targets: ["OtoAttributeValue"]),
        .library(name: "OtoRTF", targets: ["OtoRTF"]),
    ],
    dependencies: [
        .package(path: "../otorongo-coregraphics"),
    ],
    targets: [
        // Headers and link flags for the C shim; never imported by Swift.
        .systemLibrary(name: "CFreeType2", pkgConfig: "freetype2"),
        .systemLibrary(name: "CHarfBuzz", pkgConfig: "harfbuzz"),
        .systemLibrary(name: "CFontconfig", pkgConfig: "fontconfig"),
        .systemLibrary(name: "CCairoFT", pkgConfig: "cairo-ft"),
        .target(name: "COtoText", dependencies: ["CFreeType2", "CHarfBuzz", "CFontconfig", "CCairoFT"],
                linkerSettings: [.linkedLibrary("freetype"), .linkedLibrary("harfbuzz"),
                                 .linkedLibrary("fontconfig"), .linkedLibrary("cairo")]),
        .target(name: "OtoText", dependencies: [
            "COtoText", "OtoTextModel",
            .product(name: "CoreGraphics", package: "otorongo-coregraphics"),
        ], swiftSettings: [.strictMemorySafety()]),
        // The editing model: pure, no fonts (imported from ADE's textmodel).
        // It has no unsafe code, and strict memory safety keeps it that way.
        .target(name: "OtoTextModel", swiftSettings: [.strictMemorySafety(), .treatWarning("StrictMemorySafety", as: .error)]),
        // UndoManager: the toolchain's Foundation has none (spike P5.0a). No
        // dependency but Foundation, no run loop.
        .target(name: "OtoUndo", swiftSettings: [.strictMemorySafety(), .treatWarning("StrictMemorySafety", as: .error)]),
        // The base class of AppKit's attribute values (NSFont, NSColor, ...), so
        // Foundation's NSAttributedString can hold them (spike P5.0a).
        .target(name: "OtoAttributeValue", swiftSettings: [.strictMemorySafety(), .treatWarning("StrictMemorySafety", as: .error)]),
        // RTF as bytes, into a neutral model: no AppKit, no fonts (PHASE5 T4).
        .target(name: "OtoRTF", swiftSettings: [.strictMemorySafety(), .treatWarning("StrictMemorySafety", as: .error)]),
        .testTarget(name: "OtoTextTests", dependencies: ["OtoText"], resources: [.copy("Fonts")],
                    swiftSettings: [.unsafeFlags(["-Xfrontend", "-disable-cross-import-overlays"])]),
        .testTarget(name: "OtoTextModelTests", dependencies: ["OtoTextModel"]),
        .testTarget(name: "OtoRTFTests", dependencies: ["OtoRTF"]),
        .testTarget(name: "OtoUndoTests", dependencies: ["OtoUndo"]),
        .testTarget(name: "OtoAttributeValueTests", dependencies: ["OtoAttributeValue"]),
    ]
)
