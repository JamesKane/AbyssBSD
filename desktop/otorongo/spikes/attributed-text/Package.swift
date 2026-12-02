// swift-tools-version:6.0
// SPDX-License-Identifier: BSD-2-Clause
// Phase 5 spike (P5.0a): is Foundation's NSAttributedString and UndoManager
// enough to carry AppKit's text system on both hosts?
import PackageDescription

let package = Package(
    name: "AttributedTextProbe",
    targets: [
        .executableTarget(name: "AttributedTextProbe"),
    ]
)
