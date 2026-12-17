// swift-tools-version:6.2
// SPDX-License-Identifier: BSD-2-Clause
import PackageDescription
import CompilerPluginSupport
import Foundation

// swift-syntax (the macros' only external dependency) comes from GitHub unless OTO_VENDORED_SYNTAX_DIR names a checkout of
// it (tag 604.0.0, the version in Package.resolved): the ports build offline and extract it as a distfile (ports/, PHASE7 S3).
let syntax: Package.Dependency = ProcessInfo.processInfo.environment["OTO_VENDORED_SYNTAX_DIR"].map { .package(path: $0) }
    ?? .package(url: "https://github.com/swiftlang/swift-syntax.git", "602.0.0"..<"700.0.0")

// AppKit (PHASE3.md): Jaguar's Cocoa in the modern SDK's spellings. A kit:
// it depends only downward (ADR-0007) and never on the WindowServer,
// services or shell.
let package = Package(
    name: "otorongo-appkit",
    products: [
        .library(name: "AppKit", targets: ["AppKit"]),
        .library(name: "OtoRuntime", targets: ["OtoRuntime"]),
        .library(name: "WaylandClient", targets: ["WaylandClient"]),
    ],
    dependencies: [
        .package(path: "../otorongo-platform"),
        .package(path: "../otorongo-ipc"),
        .package(path: "../otorongo-coregraphics"),
        .package(path: "../otorongo-text"),
        .package(path: "../otorongo-appearance"),
        syntax,
    ],
    targets: [
        // `@Responder`: the action table, generated natively from @IBAction
        // methods; nothing where Objective-C exists (spike B).
        .macro(name: "AppKitMacros", dependencies: [
            .product(name: "SwiftSyntaxMacros", package: "swift-syntax"),
            .product(name: "SwiftCompilerPlugin", package: "swift-syntax"),
        ]),
        // `Selector` and action tables: the lowest module AppKit's classes see.
        .target(name: "OtoRuntime", dependencies: ["AppKitMacros"],
                swiftSettings: [.strictMemorySafety(), .treatWarning("StrictMemorySafety", as: .error), .unsafeFlags(["-enable-library-evolution"])]),
        // AppKit's enums and option sets, in C (ADR-0003, Phase 0 amendment).
        .target(name: "CAppKit"),
        // libwayland-client through pkg-config.
        .systemLibrary(name: "CWaylandClient", pkgConfig: "wayland-client"),
        // ADE's `surface`, adapted (P3.1). Internal: AppKit is its only user.
        // Generated client code for the protocols WaylandClient speaks
        // (tools/gen-protocols.sh), and the shm helper.
        .target(name: "CWaylandProtocols", dependencies: ["CWaylandClient"]),
        // xkbcommon through pkg-config: keycodes to keysyms and text.
        .systemLibrary(name: "CXkb", pkgConfig: "xkbcommon"),
        .target(name: "WaylandClient", dependencies: [
            "CWaylandClient", "CWaylandProtocols", "CXkb",
            .product(name: "OtoPlatform", package: "otorongo-platform"),
        ], swiftSettings: [.strictMemorySafety()]),
        // The run-loop proof (P3.1): one Foundation main run loop serving
        // Wayland, a socket and a timer. Run by WaylandClientTests.
        .executableTarget(name: "wc-runloop-probe", dependencies: ["WaylandClient", "CWaylandProtocols"], swiftSettings: [.strictMemorySafety(), .treatWarning("StrictMemorySafety", as: .error)]),
        .target(name: "AppKit", dependencies: [
            "OtoRuntime", "CAppKit", "WaylandClient",
            .product(name: "OtoPlatform", package: "otorongo-platform"),
            .product(name: "OtoIPC", package: "otorongo-ipc"),
            .product(name: "CoreGraphics", package: "otorongo-coregraphics"),
            .product(name: "OtoText", package: "otorongo-text"),
            .product(name: "OtoTextModel", package: "otorongo-text"),
            .product(name: "OtoUndo", package: "otorongo-text"),
            .product(name: "OtoAttributeValue", package: "otorongo-text"),
            .product(name: "OtoRTF", package: "otorongo-text"),
            .product(name: "Appearance", package: "otorongo-appearance"),
        ],
        // The interface imports CAppKit, a C module of this package that the
        // verifier cannot see from SwiftPM (a client gets its module map with
        // the interface), so only the verification step is off.
        swiftSettings: [.strictMemorySafety(), .treatWarning("StrictMemorySafety", as: .error), .unsafeFlags(["-enable-library-evolution", "-no-verify-emitted-module-interface"])]),
        .testTarget(name: "OtoRuntimeTests", dependencies: ["OtoRuntime"]),
        .testTarget(name: "WaylandClientTests", dependencies: ["WaylandClient", "CWaylandClient", "CWaylandProtocols", "CXkb"]),
        .testTarget(name: "AppKitTests", dependencies: [
            "AppKit", .product(name: "Appearance", package: "otorongo-appearance"),
            .product(name: "OtoIPC", package: "otorongo-ipc"),
        ],
                    swiftSettings: [.unsafeFlags(["-Xfrontend", "-disable-cross-import-overlays"])]),
    ]
)
