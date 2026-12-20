// swift-tools-version:6.2
// SPDX-License-Identifier: BSD-2-Clause
import PackageDescription

// The shell: loginwindow now; SystemUIServer, the Dock and Finder from
// Phase 4. It talks to the WindowServer as a process and through sockets,
// and never links it (ARCHITECTURE §6).
let package = Package(
    name: "otorongo-shell",
    products: [
        .executable(name: "loginwindow", targets: ["loginwindow"]),
        .executable(name: "SystemUIServer", targets: ["SystemUIServer"]),
        .executable(name: "Dock", targets: ["Dock"]),
        .executable(name: "oto-dockpost", targets: ["oto-dockpost"]),
        .executable(name: "Finder", targets: ["Finder"]),
        .executable(name: "NotificationBanner", targets: ["NotificationBanner"]),
        .executable(name: "oto-filechooser", targets: ["oto-filechooser"]),
        .executable(name: "oto-greeter", targets: ["oto-greeter"]),
        .executable(name: "oto-lock", targets: ["oto-lock"]),
        .library(name: "LoginWindowCore", targets: ["LoginWindowCore"]),
    ],
    dependencies: [
        .package(path: "../otorongo-platform"),
        .package(path: "../otorongo-ipc"),
        .package(path: "../otorongo-appkit"),
        .package(path: "../otorongo-coregraphics"),
        .package(path: "../otorongo-appearance"),
        .package(path: "../otorongo-text"),
    ],
    targets: [
        // The menu bar's logic: SystemUIServer's, apart from what it draws.
        .target(name: "MenuBarCore", dependencies: [
            .product(name: "OtoAppKit", package: "otorongo-appkit"),
            .product(name: "Appearance", package: "otorongo-appearance"),
            .product(name: "OtoTextKit", package: "otorongo-text"),
            .product(name: "OtoPlatform", package: "otorongo-platform"),
            .product(name: "OtoIPC", package: "otorongo-ipc"),
        ], swiftSettings: [.strictMemorySafety(), .treatWarning("StrictMemorySafety", as: .error)]),
        .executableTarget(name: "SystemUIServer", dependencies: [
            "MenuBarCore", .product(name: "OtoAppKit", package: "otorongo-appkit"),
            .product(name: "OtoIPC", package: "otorongo-ipc"),
            .product(name: "OtoPlatform", package: "otorongo-platform"),
            .product(name: "CoreGraphics", package: "otorongo-coregraphics"),
            .product(name: "OtoTextKit", package: "otorongo-text"),
            .product(name: "Appearance", package: "otorongo-appearance"),
        ], swiftSettings: [.strictMemorySafety(), .treatWarning("StrictMemorySafety", as: .error)]),
        // The Dock's logic and view, and the Dock itself (S3.6).
        .target(name: "DockCore", dependencies: [
            // The Trash is the Finder's.
            "FinderCore", .product(name: "OtoPlatform", package: "otorongo-platform"),
            .product(name: "OtoTextKit", package: "otorongo-text"),
            .product(name: "OtoAppKit", package: "otorongo-appkit"),
            .product(name: "Appearance", package: "otorongo-appearance"),
            .product(name: "CoreGraphics", package: "otorongo-coregraphics"),
            .product(name: "OtoIPC", package: "otorongo-ipc"),
        ], swiftSettings: [.strictMemorySafety(), .treatWarning("StrictMemorySafety", as: .error)]),
        .executableTarget(name: "Dock", dependencies: [
            "DockCore", .product(name: "OtoAppKit", package: "otorongo-appkit"),
            .product(name: "OtoIPC", package: "otorongo-ipc"),
            .product(name: "CoreGraphics", package: "otorongo-coregraphics"),
            .product(name: "OtoTextKit", package: "otorongo-text"),
            .product(name: "Appearance", package: "otorongo-appearance"),
            .product(name: "OtoPlatform", package: "otorongo-platform"),
        ], swiftSettings: [.strictMemorySafety(), .treatWarning("StrictMemorySafety", as: .error)]),
        // A change of Dock preferences posted by hand, for the smoke runs.
        .executableTarget(name: "oto-dockpost", dependencies: [
            "DockCore", .product(name: "OtoAppKit", package: "otorongo-appkit"),
            .product(name: "CoreGraphics", package: "otorongo-coregraphics"),
            .product(name: "OtoTextKit", package: "otorongo-text"),
            .product(name: "Appearance", package: "otorongo-appearance"),
            .product(name: "OtoPlatform", package: "otorongo-platform"),
            .product(name: "OtoIPC", package: "otorongo-ipc"),
        ], swiftSettings: [.strictMemorySafety(), .treatWarning("StrictMemorySafety", as: .error)]),
        // The Dock as a picture, for the reference check (S3.6).
        .executableTarget(name: "oto-dockshot", dependencies: [
            "DockCore", .product(name: "OtoAppKit", package: "otorongo-appkit"),
            .product(name: "CoreGraphics", package: "otorongo-coregraphics"),
            .product(name: "OtoTextKit", package: "otorongo-text"),
            .product(name: "Appearance", package: "otorongo-appearance"),
            .product(name: "OtoPlatform", package: "otorongo-platform"),
            .product(name: "OtoIPC", package: "otorongo-ipc"),
        ], swiftSettings: [.strictMemorySafety(), .treatWarning("StrictMemorySafety", as: .error), .unsafeFlags(["-Xfrontend", "-disable-cross-import-overlays"])]),
        .testTarget(name: "DockCoreTests", dependencies: [
            "DockCore", "FinderCore", .product(name: "OtoAppKit", package: "otorongo-appkit"),
        ], swiftSettings: [.unsafeFlags(["-Xfrontend", "-disable-cross-import-overlays"])]),
        // The notification banners (PHASE4 S7.N): the cards' layout and state,
        // their view, and the link to dbus-bridge; then the shell process.
        .target(name: "BannerCore", dependencies: [
            .product(name: "OtoAppKit", package: "otorongo-appkit"),
            .product(name: "Appearance", package: "otorongo-appearance"),
            .product(name: "OtoTextKit", package: "otorongo-text"),
            .product(name: "CoreGraphics", package: "otorongo-coregraphics"),
            .product(name: "OtoPlatform", package: "otorongo-platform"),
            .product(name: "OtoIPC", package: "otorongo-ipc"),
        ], swiftSettings: [.strictMemorySafety(), .treatWarning("StrictMemorySafety", as: .error)]),
        .executableTarget(name: "NotificationBanner", dependencies: [
            "BannerCore", .product(name: "OtoAppKit", package: "otorongo-appkit"),
            .product(name: "OtoIPC", package: "otorongo-ipc"),
            .product(name: "CoreGraphics", package: "otorongo-coregraphics"),
            .product(name: "OtoTextKit", package: "otorongo-text"),
            .product(name: "Appearance", package: "otorongo-appearance"),
            .product(name: "OtoPlatform", package: "otorongo-platform"),
        ], swiftSettings: [.strictMemorySafety(), .treatWarning("StrictMemorySafety", as: .error)]),
        // The banners as a picture (the composed look's record).
        .executableTarget(name: "oto-bannershot", dependencies: [
            "BannerCore", .product(name: "OtoAppKit", package: "otorongo-appkit"),
            .product(name: "Appearance", package: "otorongo-appearance"),
            .product(name: "CoreGraphics", package: "otorongo-coregraphics"),
            .product(name: "OtoIPC", package: "otorongo-ipc"),
            .product(name: "OtoTextKit", package: "otorongo-text"),
            .product(name: "OtoPlatform", package: "otorongo-platform"),
        ], swiftSettings: [.strictMemorySafety(), .treatWarning("StrictMemorySafety", as: .error), .unsafeFlags(["-Xfrontend", "-disable-cross-import-overlays"])]),
        .testTarget(name: "BannerCoreTests", dependencies: [
            "BannerCore", .product(name: "OtoAppKit", package: "otorongo-appkit"),
            .product(name: "Appearance", package: "otorongo-appearance"),
            .product(name: "CoreGraphics", package: "otorongo-coregraphics"),
            .product(name: "OtoIPC", package: "otorongo-ipc"),
        ], swiftSettings: [.unsafeFlags(["-Xfrontend", "-disable-cross-import-overlays"])]),
        // The file chooser a foreign application gets from the FileChooser portal (PHASE5 T3).
        .target(name: "FileChooserCore", dependencies: [
            .product(name: "OtoAppKit", package: "otorongo-appkit"),
        ], swiftSettings: [.strictMemorySafety(), .treatWarning("StrictMemorySafety", as: .error)]),
        .executableTarget(name: "oto-filechooser", dependencies: [
            "FileChooserCore", .product(name: "OtoAppKit", package: "otorongo-appkit"),
            .product(name: "CoreGraphics", package: "otorongo-coregraphics"),
            .product(name: "OtoTextKit", package: "otorongo-text"),
            .product(name: "Appearance", package: "otorongo-appearance"),
            .product(name: "OtoPlatform", package: "otorongo-platform"),
            .product(name: "OtoIPC", package: "otorongo-ipc"),
        ], swiftSettings: [.strictMemorySafety(), .treatWarning("StrictMemorySafety", as: .error), .unsafeFlags(["-Xfrontend", "-disable-cross-import-overlays"])]),
        .testTarget(name: "FileChooserCoreTests", dependencies: [
            "FileChooserCore", .product(name: "OtoAppKit", package: "otorongo-appkit"),
        ], swiftSettings: [.unsafeFlags(["-Xfrontend", "-disable-cross-import-overlays"])]),
        // The login window (PHASE6 S3): its behaviour, with no process of its own.
        .target(name: "GreeterCore", dependencies: [
            .product(name: "OtoPlatform", package: "otorongo-platform"),
            .product(name: "OtoAppKit", package: "otorongo-appkit"),
            .product(name: "Appearance", package: "otorongo-appearance"),
        ], swiftSettings: [.strictMemorySafety(), .treatWarning("StrictMemorySafety", as: .error)]),
        // The screen lock (PHASE6 S3).
        .target(name: "LockCore", dependencies: [
            .product(name: "Appearance", package: "otorongo-appearance"),
            .product(name: "CoreGraphics", package: "otorongo-coregraphics"),
            .product(name: "OtoTextKit", package: "otorongo-text"),
        ], swiftSettings: [.strictMemorySafety(), .treatWarning("StrictMemorySafety", as: .error)]),
        .executableTarget(name: "oto-lock", dependencies: [
            "LockCore", .product(name: "OtoAppKit", package: "otorongo-appkit"),
            .product(name: "OtoPlatform", package: "otorongo-platform"),
            .product(name: "CoreGraphics", package: "otorongo-coregraphics"),
            .product(name: "OtoTextKit", package: "otorongo-text"),
            .product(name: "Appearance", package: "otorongo-appearance"),
            .product(name: "OtoIPC", package: "otorongo-ipc"),
        ], swiftSettings: [.strictMemorySafety(), .treatWarning("StrictMemorySafety", as: .error),
                           .unsafeFlags(["-Xfrontend", "-disable-cross-import-overlays"])]),
        .testTarget(name: "LockCoreTests", dependencies: ["LockCore"]),
        .executableTarget(name: "oto-greeter", dependencies: [
            "GreeterCore", .product(name: "OtoAppKit", package: "otorongo-appkit"),
            .product(name: "CoreGraphics", package: "otorongo-coregraphics"),
            .product(name: "OtoTextKit", package: "otorongo-text"),
            .product(name: "Appearance", package: "otorongo-appearance"),
            .product(name: "OtoPlatform", package: "otorongo-platform"),
            .product(name: "OtoIPC", package: "otorongo-ipc"),
        ], swiftSettings: [.strictMemorySafety(), .treatWarning("StrictMemorySafety", as: .error),
                           .unsafeFlags(["-Xfrontend", "-disable-cross-import-overlays"])]),
        .testTarget(name: "GreeterCoreTests", dependencies: ["GreeterCore", .product(name: "OtoAppKit", package: "otorongo-appkit")],
                    swiftSettings: [.unsafeFlags(["-Xfrontend", "-disable-cross-import-overlays"])]),
        // The Finder: its model, windows and views (S5.6).
        .target(name: "FinderCore", dependencies: [
            .product(name: "OtoPlatform", package: "otorongo-platform"),
            .product(name: "OtoAppKit", package: "otorongo-appkit"),
            .product(name: "Appearance", package: "otorongo-appearance"),
            .product(name: "OtoTextKit", package: "otorongo-text"),
            .product(name: "CoreGraphics", package: "otorongo-coregraphics"),
        ], swiftSettings: [.strictMemorySafety(), .treatWarning("StrictMemorySafety", as: .error)]),
        // The Finder itself: installed as `Finder.app`.
        .executableTarget(name: "Finder", dependencies: [
            "FinderCore", .product(name: "OtoAppKit", package: "otorongo-appkit"),
            .product(name: "OtoIPC", package: "otorongo-ipc"),
            .product(name: "OtoPlatform", package: "otorongo-platform"),
            .product(name: "CoreGraphics", package: "otorongo-coregraphics"),
            .product(name: "OtoTextKit", package: "otorongo-text"),
            .product(name: "Appearance", package: "otorongo-appearance"),
        ], swiftSettings: [.strictMemorySafety(), .treatWarning("StrictMemorySafety", as: .error), .unsafeFlags(["-Xfrontend", "-disable-cross-import-overlays"])]),
        // Finder windows showing what the references' show, for the live
        // reference checks (S5.6).
        .executableTarget(name: "oto-finderscene", dependencies: [
            "FinderCore", .product(name: "OtoAppKit", package: "otorongo-appkit"),
            .product(name: "CoreGraphics", package: "otorongo-coregraphics"),
            .product(name: "OtoTextKit", package: "otorongo-text"),
            .product(name: "Appearance", package: "otorongo-appearance"),
            .product(name: "OtoPlatform", package: "otorongo-platform"),
            .product(name: "OtoIPC", package: "otorongo-ipc"),
        ], swiftSettings: [.strictMemorySafety(), .treatWarning("StrictMemorySafety", as: .error), .unsafeFlags(["-Xfrontend", "-disable-cross-import-overlays"])]),
        .testTarget(name: "FinderCoreTests", dependencies: [
            "FinderCore", .product(name: "OtoAppKit", package: "otorongo-appkit"),
        ], swiftSettings: [.unsafeFlags(["-Xfrontend", "-disable-cross-import-overlays"])]),
        // The menu extras' helpers: separate processes, so that one that
        // crashes takes only its own item (P4.0d).
        .target(name: "MenuExtras", dependencies: [
            .product(name: "OtoPlatform", package: "otorongo-platform"),
            .product(name: "OtoIPC", package: "otorongo-ipc"),
            .product(name: "CoreGraphics", package: "otorongo-coregraphics"),
            .product(name: "Appearance", package: "otorongo-appearance"),
        ], swiftSettings: [.strictMemorySafety(), .treatWarning("StrictMemorySafety", as: .error)]),
        .executableTarget(name: "oto-menuextra-clock", dependencies: ["MenuExtras"], swiftSettings: [.strictMemorySafety(), .treatWarning("StrictMemorySafety", as: .error)]),
        .executableTarget(name: "oto-menuextra-volume", dependencies: [
            "MenuExtras", .product(name: "OtoPlatform", package: "otorongo-platform"),
        ], swiftSettings: [.strictMemorySafety(), .treatWarning("StrictMemorySafety", as: .error)]),
        // The bar as a picture, for the reference check (S2.9).
        .executableTarget(name: "oto-barshot", dependencies: [
            "MenuBarCore", "MenuExtras", .product(name: "OtoAppKit", package: "otorongo-appkit"),
            .product(name: "CoreGraphics", package: "otorongo-coregraphics"),
            .product(name: "OtoIPC", package: "otorongo-ipc"),
            .product(name: "OtoPlatform", package: "otorongo-platform"),
            .product(name: "OtoTextKit", package: "otorongo-text"),
            .product(name: "Appearance", package: "otorongo-appearance"),
        ], swiftSettings: [.strictMemorySafety(), .treatWarning("StrictMemorySafety", as: .error), .unsafeFlags(["-Xfrontend", "-disable-cross-import-overlays"])]),
        .testTarget(name: "MenuExtrasTests", dependencies: [
            "MenuExtras", .product(name: "OtoIPC", package: "otorongo-ipc"),
            .product(name: "OtoPlatform", package: "otorongo-platform"),
        ]),
        .testTarget(name: "MenuBarCoreTests", dependencies: [
            "MenuBarCore", .product(name: "OtoAppKit", package: "otorongo-appkit"),
            .product(name: "OtoIPC", package: "otorongo-ipc"),
        ],
                    swiftSettings: [.unsafeFlags(["-Xfrontend", "-disable-cross-import-overlays"])]),
        .target(name: "LoginWindowCore", dependencies: [
            .product(name: "OtoPlatform", package: "otorongo-platform"),
            .product(name: "OtoIPC", package: "otorongo-ipc"),
        ], swiftSettings: [.strictMemorySafety(), .treatWarning("StrictMemorySafety", as: .error)]),
        .executableTarget(name: "loginwindow", dependencies: [
            "LoginWindowCore", .product(name: "OtoIPC", package: "otorongo-ipc"),
        ], swiftSettings: [.strictMemorySafety(), .treatWarning("StrictMemorySafety", as: .error)]),
        // A stand-in WindowServer for the tests: it listens where it is told
        // to, as the real one will, and nothing more.
        .executableTarget(name: "FakeWindowServer", swiftSettings: [.strictMemorySafety(), .treatWarning("StrictMemorySafety", as: .error)]),
        // A stand-in bootstrapd: listens where it is told and reports grants.
        .executableTarget(name: "FakeBootstrapd", dependencies: [
            .product(name: "OtoPlatform", package: "otorongo-platform"),
            .product(name: "OtoIPC", package: "otorongo-ipc"),
        ], swiftSettings: [.strictMemorySafety(), .treatWarning("StrictMemorySafety", as: .error)]),
        .testTarget(name: "LoginWindowCoreTests", dependencies: [
            "LoginWindowCore", "FakeWindowServer", "FakeBootstrapd",
            .product(name: "OtoPlatform", package: "otorongo-platform"),
            .product(name: "OtoIPC", package: "otorongo-ipc"),
        ]),
    ]
)
