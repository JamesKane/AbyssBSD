// SPDX-License-Identifier: BSD-2-Clause
//
// The files a drag carries.

@_spi(Otorongo) import AppKit

@MainActor
enum DraggedFiles {
    /// The most taken from one drag.
    static let limit = 4096

    static func of(_ info: any NSDraggingInfo) -> [FilePath] {
        let urls = info.draggingPasteboard.readObjects(forClasses: [NSURL.self], options: nil) as? [URL] ?? []
        return urls.prefix(limit).compactMap { $0.isFileURL ? FilePath($0.path) : nil }
    }
}
