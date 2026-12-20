// swift-tools-version:6.2
// SPDX-License-Identifier: BSD-2-Clause
import PackageDescription

let package = Package(
    name: "otorongo-platform",
    products: [.library(name: "OtoPlatform", type: .dynamic, targets: ["OtoPlatform"])],
    targets: [
        // Thin C for what Swift cannot reach: macros (cmsg), per-OS calls,
        // and everything that runs between fork and exec.
        .target(name: "COtoPlatform"),
        .target(name: "OtoPlatform", dependencies: ["COtoPlatform"],
                swiftSettings: [.strictMemorySafety(), .treatWarning("StrictMemorySafety", as: .error), .enableUpcomingFeature("MemberImportVisibility")]),
        // A helper for the descriptor-passing test, which needs a process
        // that owns its descriptor numbers.
        .executableTarget(name: "FDCollider", dependencies: ["OtoPlatform"], swiftSettings: [.strictMemorySafety(), .treatWarning("StrictMemorySafety", as: .error)]),
        .testTarget(name: "OtoPlatformTests", dependencies: ["OtoPlatform", "FDCollider"]),
    ]
)
