// swift-tools-version:6.2
// SPDX-License-Identifier: BSD-2-Clause
import PackageDescription

// Sample apps for the two-SDK test (PHASE3 P3.9, FRAMEWORKS §4): the same
// sources build against Otorongo's AppKit here and against Apple's on a Mac.
// They use only public AppKit, spelled as the modern SDK spells it, and
// only API that existed in Mac OS X 10.2 (samples/TWO-SDK.md lists it).
//
// The only Mac-specific line is in this manifest: on Apple platforms the
// `@Responder` macro comes from samples/otorongo-actions, where it expands
// to nothing; on Otorongo, AppKit provides it.
#if os(macOS)
let dependencies: [Package.Dependency] = [.package(path: "../../samples/otorongo-actions")]
let appKit: [Target.Dependency] = [.product(name: "OtorongoActions", package: "otorongo-actions")]
let testSettings: [SwiftSetting] = []
#else
let dependencies: [Package.Dependency] = [
    .package(path: "../otorongo-appkit"), .package(path: "../otorongo-coregraphics"), .package(path: "../otorongo-text"),
]
// The kits are shared libraries, and a program that uses a kit's symbols links that library itself.
let appKit: [Target.Dependency] = [
    .product(name: "OtoAppKit", package: "otorongo-appkit"),
    .product(name: "CoreGraphics", package: "otorongo-coregraphics"),
    .product(name: "OtoTextKit", package: "otorongo-text"),
]
// swift-testing's cross-import overlay for a module named CoreGraphics
// exists only on Apple platforms (PHASE1 P1.6).
let testSettings: [SwiftSetting] = [.unsafeFlags(["-Xfrontend", "-disable-cross-import-overlays"])]
#endif

let strict: [SwiftSetting] = [.strictMemorySafety(), .treatWarning("StrictMemorySafety", as: .error)]

let package = Package(
    name: "otorongo-samples",
    platforms: [.macOS(.v14)],
    products: [
        .executable(name: "CurrencyConverter", targets: ["CurrencyConverter"]),
        .executable(name: "Tally", targets: ["Tally"]),
        .executable(name: "Scribble", targets: ["Scribble"]),
        .executable(name: "TextTools", targets: ["TextTools"]),
    ],
    dependencies: dependencies,
    targets: [
        .executableTarget(name: "CurrencyConverter", dependencies: appKit, swiftSettings: strict),
        .executableTarget(name: "Tally", dependencies: appKit, swiftSettings: strict),
        .executableTarget(name: "Scribble", dependencies: appKit, swiftSettings: strict),
        .testTarget(name: "ScribbleTests", dependencies: ["Scribble"] + appKit, swiftSettings: testSettings),
        .executableTarget(name: "TextTools", dependencies: appKit, swiftSettings: strict),
        .testTarget(name: "TextToolsTests", dependencies: ["TextTools"] + appKit, swiftSettings: testSettings),
        .testTarget(name: "TallyTests", dependencies: ["Tally"] + appKit, swiftSettings: testSettings),
        .testTarget(name: "CurrencyConverterTests", dependencies: ["CurrencyConverter"] + appKit,
                    swiftSettings: testSettings),
    ]
)
