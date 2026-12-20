// swift-tools-version:6.2
// SPDX-License-Identifier: BSD-2-Clause
import PackageDescription

let package = Package(
    name: "otorongo-coregraphics",
    products: [.library(name: "CoreGraphics", type: .dynamic, targets: ["CoreGraphics"])],
    targets: [
        // cairo + pixman: the private v1 backend (PHASE1 P1.5). Never visible
        // in CoreGraphics' public API.
        .systemLibrary(name: "CCairo", pkgConfig: "cairo"),
        // libjpeg-turbo, for JPEG (Preview, PHASE5 P5.0c; LICENSES.md).
        .systemLibrary(name: "CJPEG", pkgConfig: "libjpeg"),
        .target(name: "CGJPEG", dependencies: ["CJPEG"]),
        // Small C helpers the backend needs (shadow blur).
        .target(name: "CGBackend", linkerSettings: [.linkedLibrary("m")]),
        .target(
            name: "CoreGraphics",
            dependencies: ["CCairo", "CGBackend", "CGJPEG"],
            swiftSettings: [.strictMemorySafety(), .unsafeFlags(["-enable-library-evolution"])]
        ),
        // swift-testing declares a cross-import overlay for a module named
        // CoreGraphics (_Testing_CoreGraphics) that exists only on Apple
        // platforms; turn cross-import overlays off so `import Testing` and
        // `import CoreGraphics` can meet here.
        .testTarget(name: "CoreGraphicsTests", dependencies: ["CoreGraphics"],
                    swiftSettings: [.unsafeFlags(["-Xfrontend", "-disable-cross-import-overlays"])]),
    ]
)
