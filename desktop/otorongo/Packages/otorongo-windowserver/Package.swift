// swift-tools-version:6.2
// SPDX-License-Identifier: BSD-2-Clause
import PackageDescription

// The WindowServer: Otorongo's Wayland compositor (PHASE2.md). It depends on
// the kits below it (platform, ipc, CoreGraphics, Appearance) and never on
// AppKit (ARCHITECTURE §6).
let package = Package(
    name: "otorongo-windowserver",
    products: [
        .executable(name: "WindowServer", targets: ["WindowServer"]),
        .library(name: "WindowServerCore", targets: ["WindowServerCore"]),
    ],
    dependencies: [
        .package(path: "../otorongo-platform"),
        .package(path: "../otorongo-ipc"),
        .package(path: "../otorongo-coregraphics"),
        .package(path: "../otorongo-text"),
        .package(path: "../otorongo-appearance"),
    ],
    targets: [
        // System libraries through pkg-config: only a systemLibrary can carry
        // `pkgConfig:`, and dependents inherit its flags (ADE HANDOFF §2.29).
        // wlroots is pinned to 0.20 on both hosts.
        .systemLibrary(name: "CWlrootsSys", pkgConfig: "wlroots-0.20"),
        .systemLibrary(name: "CWaylandServer", pkgConfig: "wayland-server"),
        .systemLibrary(name: "CXkb", pkgConfig: "xkbcommon"),
        .systemLibrary(name: "CPixman", pkgConfig: "pixman-1"),
        // libwayland's event model is macros; this is the trampoline.
        // libxcb: the X window's own _NET_WM_PID, where the X server gives wlroots none (CWlroots/xwayland.c).
        .target(name: "CWlroots", dependencies: ["CWlrootsSys", "CWaylandServer"], linkerSettings: [.linkedLibrary("xcb")]),
        // Counts allocations by interposing the allocator. Works only in an
        // executable, never in an .xctest bundle (ADE HANDOFF §2.37).
        .target(name: "CAllocProbe"),
        .target(name: "WindowServerCore", dependencies: [
            "CWlroots", "CXkb", "CPixman",
            .product(name: "OtoPlatform", package: "otorongo-platform"),
            .product(name: "OtoIPC", package: "otorongo-ipc"),
            .product(name: "CoreGraphics", package: "otorongo-coregraphics"),
            .product(name: "OtoTextKit", package: "otorongo-text"),
            .product(name: "Appearance", package: "otorongo-appearance"),
        ], swiftSettings: [.strictMemorySafety()]),
        .executableTarget(name: "WindowServer", dependencies: ["WindowServerCore", "CAllocProbe"], swiftSettings: [.strictMemorySafety(), .treatWarning("StrictMemorySafety", as: .error)]),
        // A Wayland client the tests drive as an application would (P2.5).
        .systemLibrary(name: "CWaylandClient", pkgConfig: "wayland-client"),
        .target(name: "CWaylandTestClient", dependencies: ["CWaylandClient"]),
        .testTarget(name: "WindowServerCoreTests", dependencies: ["WindowServerCore", "CWlroots", "CWaylandTestClient"],
                    swiftSettings: [.unsafeFlags(["-Xfrontend", "-disable-cross-import-overlays"])]),

        // Test clients (P2.13): real Wayland clients in C, from ADE's test
        // harness, for the benches and the protocol tests. Not part of the
        // product. Their protocol code is generated from Protocols/clients by
        // tools/gen-protocols.sh.
        .target(name: "COtoTestProtocols", dependencies: ["CWaylandClient"]),
        .executableTarget(name: "oto-present", dependencies: ["COtoTestProtocols", "CWaylandClient"]),
        .executableTarget(name: "oto-adversary", dependencies: ["COtoTestProtocols", "CWaylandClient"]),
        .executableTarget(name: "oto-vpointer", dependencies: ["COtoTestProtocols", "CWaylandClient"]),
        .executableTarget(name: "oto-vkeyboard", dependencies: ["COtoTestProtocols", "CWaylandClient", "CXkb"]),
        .executableTarget(name: "oto-lockclient", dependencies: ["COtoTestProtocols", "CWaylandClient"]),
        // A stand-in for the menu bar: prints otorongo_shell_v1 `focused` events (PHASE3 exit 6).
        .executableTarget(name: "oto-shellwatch", dependencies: ["CWaylandTestClient", "CWlroots"]),
        // One process that is a shell client and a service, for tools/smoke.
        .executableTarget(name: "oto-shellprobe", dependencies: [
            "CWaylandTestClient", "CWlroots", .product(name: "OtoIPC", package: "otorongo-ipc"),
        ], swiftSettings: [.strictMemorySafety(), .treatWarning("StrictMemorySafety", as: .error)]),
        // A screen made by the real WindowServer, for refcheck's live scenes
        // (P2.12): the server and the test client in one process.
        .executableTarget(name: "oto-livescene", dependencies: [
            "WindowServerCore", "CWaylandTestClient", "CWlroots",
            .product(name: "CoreGraphics", package: "otorongo-coregraphics"),
        ], swiftSettings: [.strictMemorySafety(), .treatWarning("StrictMemorySafety", as: .error)]),
        // The effect lanes of the benches (docs/EFFECTS.md §5): the server and
        // the test client in one process, effects on, frames measured.
        .executableTarget(name: "oto-effectbench", dependencies: [
            "WindowServerCore", "CWaylandTestClient", "CWlroots",
        ], swiftSettings: [.strictMemorySafety(), .treatWarning("StrictMemorySafety", as: .error)]),
        .testTarget(name: "TestClientTests", dependencies: [
            .product(name: "CoreGraphics", package: "otorongo-coregraphics"),
        ], swiftSettings: [.unsafeFlags(["-Xfrontend", "-disable-cross-import-overlays"])]),
    ]
)
