// swift-tools-version:6.0
// SPDX-License-Identifier: BSD-2-Clause
import PackageDescription

let package = Package(
    name: "otorongo-coregraphics",
    products: [.library(name: "CoreGraphics", targets: ["CoreGraphics"])],
    dependencies: [
        .package(path: "../otorongo-platform"),
    ],
    targets: [
        // cairo + pixman: the private v1 backend (PHASE1 P1.5). Never visible
        // in CoreGraphics' public API.
        .systemLibrary(name: "CCairo", pkgConfig: "cairo"),
        // Small C helpers the backend needs (shadow blur).
        .target(name: "CGBackend", linkerSettings: [.linkedLibrary("m")]),
        .target(
            name: "CoreGraphics",
            dependencies: ["CCairo", "CGBackend"],
            swiftSettings: [.unsafeFlags(["-enable-library-evolution"])]
        ),
        // swift-testing declares a cross-import overlay for a module named
        // CoreGraphics (_Testing_CoreGraphics) that exists only on Apple
        // platforms; turn cross-import overlays off so `import Testing` and
        // `import CoreGraphics` can meet here.
        .testTarget(name: "CoreGraphicsTests", dependencies: ["CoreGraphics"],
                    swiftSettings: [.unsafeFlags(["-Xfrontend", "-disable-cross-import-overlays"])]),
    ]
)
