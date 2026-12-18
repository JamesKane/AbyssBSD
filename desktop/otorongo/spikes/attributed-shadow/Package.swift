// swift-tools-version:6.0
// SPDX-License-Identifier: BSD-2-Clause
// Phase 5 spike (P5.0a), follow-up: does a type declared in a module that
// imports Foundation shadow Foundation's of the same name in a client that
// imports both, on both hosts?
import PackageDescription

let package = Package(name: "AttributedShadow", targets: [
    .target(name: "Kit"),
    .executableTarget(name: "App", dependencies: ["Kit"]),
])
