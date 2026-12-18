// swift-tools-version:6.0
// SPDX-License-Identifier: BSD-2-Clause
// Phase 0 spike (a): what the toolchain's Foundation gives Otorongo on FreeBSD.
import PackageDescription

let package = Package(
    name: "FoundationProbe",
    targets: [
        .executableTarget(name: "FoundationProbe"),
    ]
)
