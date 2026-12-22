// swift-tools-version:6.2
// SPDX-License-Identifier: BSD-2-Clause
import PackageDescription

// The applications: TextEdit now (PHASE5 T4); Terminal, Preview and Activity
// Monitor follow. An application is a kit client, like any other: it depends
// on the kits and never on the shell, the services or the WindowServer
// (ADR-0007). Each has a `...Core` library, with its documents, windows and
// menus, so that its tests need no process of their own.
let package = Package(
    name: "otorongo-apps",
    products: [
        .executable(name: "TextEdit", targets: ["TextEdit"]),
        .library(name: "TerminalEngine", targets: ["TerminalEngine"]),
        .library(name: "TerminalCore", targets: ["TerminalCore"]),
        .executable(name: "Terminal", targets: ["Terminal"]),
        .executable(name: "oto-terminalscene", targets: ["oto-terminalscene"]),
        .executable(name: "oto-terminalsmoke", targets: ["oto-terminalsmoke"]),
        .executable(name: "oto-servicessmoke", targets: ["oto-servicessmoke"]),
        .executable(name: "ActivityMonitor", targets: ["ActivityMonitor"]),
        .executable(name: "Preview", targets: ["Preview"]),
        .library(name: "PrefPaneKit", targets: ["PrefPaneKit"]),
        .library(name: "SystemPreferencesCore", targets: ["SystemPreferencesCore"]),
        .library(name: "SystemPreferencesPanes", targets: ["SystemPreferencesPanes"]),
        .executable(name: "SystemPreferences", targets: ["SystemPreferences"]),
        .executable(name: "oto-prefsscene", targets: ["oto-prefsscene"]),
        .library(name: "PreviewCore", targets: ["PreviewCore"]),
        .executable(name: "oto-activityscene", targets: ["oto-activityscene"]),
        .library(name: "SystemProfilerCore", targets: ["SystemProfilerCore"]),
        .executable(name: "SystemProfiler", targets: ["SystemProfiler"]),
        .executable(name: "oto-profilerscene", targets: ["oto-profilerscene"]),
        .library(name: "TextEditCore", targets: ["TextEditCore"]),
        .executable(name: "oto-texteditscene", targets: ["oto-texteditscene"]),
    ],
    dependencies: [
        .package(path: "../otorongo-ipc"),
        .package(path: "../otorongo-appkit"),
        .package(path: "../otorongo-text"),
        .package(path: "../otorongo-platform"),
        .package(path: "../otorongo-appearance"),
        .package(path: "../otorongo-coregraphics"),
    ],
    targets: [
        // Terminal's emulator: bytes in, a grid of cells out; no window, no pty (PHASE5 T5).
        .target(name: "TerminalEngine", swiftSettings: [.strictMemorySafety(), .treatWarning("StrictMemorySafety", as: .error)]),
        .testTarget(name: "TerminalEngineTests", dependencies: ["TerminalEngine"]),
        .target(name: "TerminalCore", dependencies: [
            "TerminalEngine", .product(name: "OtoAppKit", package: "otorongo-appkit"),
            .product(name: "OtoPlatform", package: "otorongo-platform"),
        ], swiftSettings: [.strictMemorySafety(), .treatWarning("StrictMemorySafety", as: .error)]),
        .executableTarget(name: "Terminal", dependencies: [
            "TerminalCore", .product(name: "OtoAppKit", package: "otorongo-appkit"),
            .product(name: "CoreGraphics", package: "otorongo-coregraphics"),
            .product(name: "OtoTextKit", package: "otorongo-text"),
            .product(name: "Appearance", package: "otorongo-appearance"),
            .product(name: "OtoPlatform", package: "otorongo-platform"),
            .product(name: "OtoIPC", package: "otorongo-ipc"),
        ], swiftSettings: [.strictMemorySafety(), .treatWarning("StrictMemorySafety", as: .error),
                           .unsafeFlags(["-Xfrontend", "-disable-cross-import-overlays"])]),
        // Terminal's window as a picture, for the reference check (PHASE5 T5).
        .executableTarget(name: "oto-terminalscene", dependencies: [
            "TerminalCore", .product(name: "OtoAppKit", package: "otorongo-appkit"),
            .product(name: "CoreGraphics", package: "otorongo-coregraphics"),
            .product(name: "OtoTextKit", package: "otorongo-text"),
            .product(name: "Appearance", package: "otorongo-appearance"),
            .product(name: "OtoPlatform", package: "otorongo-platform"),
            .product(name: "OtoIPC", package: "otorongo-ipc"),
        ], swiftSettings: [.strictMemorySafety(), .treatWarning("StrictMemorySafety", as: .error),
                           .unsafeFlags(["-Xfrontend", "-disable-cross-import-overlays"])]),
        .executableTarget(name: "oto-terminalsmoke", dependencies: [
            "TerminalCore", "TerminalEngine", .product(name: "OtoAppKit", package: "otorongo-appkit"),
            .product(name: "CoreGraphics", package: "otorongo-coregraphics"),
            .product(name: "OtoTextKit", package: "otorongo-text"),
            .product(name: "Appearance", package: "otorongo-appearance"),
            .product(name: "OtoPlatform", package: "otorongo-platform"),
            .product(name: "OtoIPC", package: "otorongo-ipc"),
        ], swiftSettings: [.unsafeFlags(["-Xfrontend", "-disable-cross-import-overlays"])]),
        // Activity Monitor (PHASE5 T7): Jaguar's Process Listing.
        .target(name: "ActivityMonitorCore", dependencies: [
            .product(name: "OtoAppKit", package: "otorongo-appkit"),
            .product(name: "OtoPlatform", package: "otorongo-platform"),
        ], swiftSettings: [.strictMemorySafety(), .treatWarning("StrictMemorySafety", as: .error),
                           .unsafeFlags(["-Xfrontend", "-disable-cross-import-overlays"])]),
        .executableTarget(name: "ActivityMonitor", dependencies: [
            "ActivityMonitorCore", .product(name: "OtoAppKit", package: "otorongo-appkit"),
            .product(name: "CoreGraphics", package: "otorongo-coregraphics"),
            .product(name: "OtoTextKit", package: "otorongo-text"),
            .product(name: "Appearance", package: "otorongo-appearance"),
            .product(name: "OtoPlatform", package: "otorongo-platform"),
            .product(name: "OtoIPC", package: "otorongo-ipc"),
        ], swiftSettings: [.strictMemorySafety(), .treatWarning("StrictMemorySafety", as: .error),
                           .unsafeFlags(["-Xfrontend", "-disable-cross-import-overlays"])]),
        // Its window as a picture, for the reference check.
        .executableTarget(name: "oto-activityscene", dependencies: [
            "ActivityMonitorCore", .product(name: "OtoAppKit", package: "otorongo-appkit"),
            .product(name: "CoreGraphics", package: "otorongo-coregraphics"),
            .product(name: "OtoTextKit", package: "otorongo-text"),
            .product(name: "Appearance", package: "otorongo-appearance"),
            .product(name: "OtoPlatform", package: "otorongo-platform"),
            .product(name: "OtoIPC", package: "otorongo-ipc"),
        ], swiftSettings: [.strictMemorySafety(), .treatWarning("StrictMemorySafety", as: .error),
                           .unsafeFlags(["-Xfrontend", "-disable-cross-import-overlays"])]),
        .testTarget(name: "ActivityMonitorCoreTests", dependencies: [
            "ActivityMonitorCore", .product(name: "OtoAppKit", package: "otorongo-appkit"),
            .product(name: "OtoPlatform", package: "otorongo-platform"),
        ], swiftSettings: [.unsafeFlags(["-Xfrontend", "-disable-cross-import-overlays"])]),
        // System Profiler (backlog D42): Jaguar's Apple System Profiler, opened by About This Computer's More Info….
        .target(name: "SystemProfilerCore", dependencies: [
            .product(name: "OtoAppKit", package: "otorongo-appkit"),
            .product(name: "OtoPlatform", package: "otorongo-platform"),
        ], swiftSettings: [.strictMemorySafety(), .treatWarning("StrictMemorySafety", as: .error),
                           .unsafeFlags(["-Xfrontend", "-disable-cross-import-overlays"])]),
        .executableTarget(name: "SystemProfiler", dependencies: [
            "SystemProfilerCore", .product(name: "OtoAppKit", package: "otorongo-appkit"),
            .product(name: "CoreGraphics", package: "otorongo-coregraphics"),
            .product(name: "OtoTextKit", package: "otorongo-text"),
            .product(name: "Appearance", package: "otorongo-appearance"),
            .product(name: "OtoPlatform", package: "otorongo-platform"),
            .product(name: "OtoIPC", package: "otorongo-ipc"),
        ], swiftSettings: [.strictMemorySafety(), .treatWarning("StrictMemorySafety", as: .error),
                           .unsafeFlags(["-Xfrontend", "-disable-cross-import-overlays"])]),
        // Its window as a picture, with recorded facts.
        .executableTarget(name: "oto-profilerscene", dependencies: [
            "SystemProfilerCore", .product(name: "OtoAppKit", package: "otorongo-appkit"),
            .product(name: "CoreGraphics", package: "otorongo-coregraphics"),
            .product(name: "OtoTextKit", package: "otorongo-text"),
            .product(name: "Appearance", package: "otorongo-appearance"),
            .product(name: "OtoPlatform", package: "otorongo-platform"),
            .product(name: "OtoIPC", package: "otorongo-ipc"),
        ], swiftSettings: [.strictMemorySafety(), .treatWarning("StrictMemorySafety", as: .error),
                           .unsafeFlags(["-Xfrontend", "-disable-cross-import-overlays"])]),
        .testTarget(name: "SystemProfilerCoreTests", dependencies: [
            "SystemProfilerCore", .product(name: "OtoAppKit", package: "otorongo-appkit"),
            .product(name: "OtoPlatform", package: "otorongo-platform"),
        ], resources: [.copy("Fixtures")],
           swiftSettings: [.unsafeFlags(["-Xfrontend", "-disable-cross-import-overlays"])]),
        // A requestor in a real session: chooses a service through the Services
        // menu (PHASE5 T6). A development tool, not part of the product.
        .executableTarget(name: "oto-servicessmoke", dependencies: [
            .product(name: "OtoAppKit", package: "otorongo-appkit"),
            .product(name: "CoreGraphics", package: "otorongo-coregraphics"),
            .product(name: "OtoTextKit", package: "otorongo-text"),
            .product(name: "Appearance", package: "otorongo-appearance"),
            .product(name: "OtoPlatform", package: "otorongo-platform"),
            .product(name: "OtoIPC", package: "otorongo-ipc"),
        ], swiftSettings: [.unsafeFlags(["-Xfrontend", "-disable-cross-import-overlays"])]),
        .testTarget(name: "TerminalCoreTests", dependencies: [
            "TerminalCore", "TerminalEngine", .product(name: "OtoAppKit", package: "otorongo-appkit"),
        ], swiftSettings: [.unsafeFlags(["-Xfrontend", "-disable-cross-import-overlays"])]),
        .target(name: "TextEditCore", dependencies: [
            .product(name: "OtoAppKit", package: "otorongo-appkit"),
            .product(name: "OtoTextKit", package: "otorongo-text"),
        ], swiftSettings: [.strictMemorySafety(), .treatWarning("StrictMemorySafety", as: .error)]),
        .executableTarget(name: "TextEdit", dependencies: [
            "TextEditCore", .product(name: "OtoAppKit", package: "otorongo-appkit"),
            .product(name: "CoreGraphics", package: "otorongo-coregraphics"),
            .product(name: "OtoTextKit", package: "otorongo-text"),
            .product(name: "Appearance", package: "otorongo-appearance"),
            .product(name: "OtoPlatform", package: "otorongo-platform"),
            .product(name: "OtoIPC", package: "otorongo-ipc"),
        ], swiftSettings: [.strictMemorySafety(), .treatWarning("StrictMemorySafety", as: .error),
                           .unsafeFlags(["-Xfrontend", "-disable-cross-import-overlays"])]),
        // TextEdit's window as a picture, for the reference check (PHASE5 T4).
        .executableTarget(name: "oto-texteditscene", dependencies: [
            "TextEditCore", .product(name: "OtoAppKit", package: "otorongo-appkit"),
            .product(name: "CoreGraphics", package: "otorongo-coregraphics"),
            .product(name: "OtoTextKit", package: "otorongo-text"),
            .product(name: "Appearance", package: "otorongo-appearance"),
            .product(name: "OtoPlatform", package: "otorongo-platform"),
            .product(name: "OtoIPC", package: "otorongo-ipc"),
        ], swiftSettings: [.strictMemorySafety(), .treatWarning("StrictMemorySafety", as: .error),
                           .unsafeFlags(["-Xfrontend", "-disable-cross-import-overlays"])]),
        .testTarget(name: "TextEditCoreTests", dependencies: [
            "TextEditCore", .product(name: "OtoAppKit", package: "otorongo-appkit"),
            .product(name: "OtoTextKit", package: "otorongo-text"),
        ], swiftSettings: [.unsafeFlags(["-Xfrontend", "-disable-cross-import-overlays"])]),
        // Preview (PHASE5 T7): pictures in PNG, JPEG, GIF and TIFF.
        .target(name: "PreviewCore", dependencies: [
            .product(name: "OtoAppKit", package: "otorongo-appkit"),
        ], swiftSettings: [.strictMemorySafety(), .treatWarning("StrictMemorySafety", as: .error)]),
        .executableTarget(name: "Preview", dependencies: [
            "PreviewCore", .product(name: "OtoAppKit", package: "otorongo-appkit"),
            .product(name: "CoreGraphics", package: "otorongo-coregraphics"),
            .product(name: "OtoTextKit", package: "otorongo-text"),
            .product(name: "Appearance", package: "otorongo-appearance"),
            .product(name: "OtoPlatform", package: "otorongo-platform"),
            .product(name: "OtoIPC", package: "otorongo-ipc"),
        ], swiftSettings: [.strictMemorySafety(), .treatWarning("StrictMemorySafety", as: .error),
                           .unsafeFlags(["-Xfrontend", "-disable-cross-import-overlays"])]),
        // System Preferences (PHASE6 S1): the pane base, the shell and the program.
        .target(name: "PrefPaneKit", dependencies: [
            .product(name: "OtoAppKit", package: "otorongo-appkit"),
        ], swiftSettings: [.strictMemorySafety(), .treatWarning("StrictMemorySafety", as: .error)]),
        .target(name: "SystemPreferencesCore", dependencies: [
            "PrefPaneKit", .product(name: "OtoAppKit", package: "otorongo-appkit"),
        ], swiftSettings: [.strictMemorySafety(), .treatWarning("StrictMemorySafety", as: .error)]),
        // The panes themselves, one file each (PHASE6 S2).
        .target(name: "SystemPreferencesPanes", dependencies: [
            "PrefPaneKit", .product(name: "OtoAppKit", package: "otorongo-appkit"),
            .product(name: "OtoPlatform", package: "otorongo-platform"),
            .product(name: "OtoIPC", package: "otorongo-ipc"),
        ], swiftSettings: [.strictMemorySafety(), .treatWarning("StrictMemorySafety", as: .error)]),
        .testTarget(name: "SystemPreferencesPanesTests", dependencies: [
            "SystemPreferencesPanes", "PrefPaneKit", .product(name: "OtoAppKit", package: "otorongo-appkit"),
            .product(name: "OtoIPC", package: "otorongo-ipc"),
        ], swiftSettings: [.unsafeFlags(["-Xfrontend", "-disable-cross-import-overlays"])]),
        .executableTarget(name: "SystemPreferences", dependencies: [
            "SystemPreferencesCore", "SystemPreferencesPanes", .product(name: "OtoAppKit", package: "otorongo-appkit"),
            .product(name: "CoreGraphics", package: "otorongo-coregraphics"),
            .product(name: "OtoTextKit", package: "otorongo-text"),
            .product(name: "Appearance", package: "otorongo-appearance"),
            .product(name: "OtoPlatform", package: "otorongo-platform"),
            .product(name: "OtoIPC", package: "otorongo-ipc"),
        ], swiftSettings: [.strictMemorySafety(), .treatWarning("StrictMemorySafety", as: .error),
                           .unsafeFlags(["-Xfrontend", "-disable-cross-import-overlays"])]),
        .executableTarget(name: "oto-prefsscene", dependencies: [
            "SystemPreferencesCore", "SystemPreferencesPanes", "PrefPaneKit", .product(name: "OtoAppKit", package: "otorongo-appkit"),
            .product(name: "CoreGraphics", package: "otorongo-coregraphics"),
            .product(name: "OtoTextKit", package: "otorongo-text"),
            .product(name: "Appearance", package: "otorongo-appearance"),
            .product(name: "OtoPlatform", package: "otorongo-platform"),
            .product(name: "OtoIPC", package: "otorongo-ipc"),
        ], swiftSettings: [.strictMemorySafety(), .treatWarning("StrictMemorySafety", as: .error),
                           .unsafeFlags(["-Xfrontend", "-disable-cross-import-overlays"])]),
        .testTarget(name: "SystemPreferencesCoreTests", dependencies: [
            "SystemPreferencesCore", "PrefPaneKit", .product(name: "OtoAppKit", package: "otorongo-appkit"),
        ], swiftSettings: [.unsafeFlags(["-Xfrontend", "-disable-cross-import-overlays"])]),
        .testTarget(name: "PreviewCoreTests", dependencies: [
            "PreviewCore", .product(name: "OtoAppKit", package: "otorongo-appkit"),
        ], swiftSettings: [.unsafeFlags(["-Xfrontend", "-disable-cross-import-overlays"])]),
    ]
)
