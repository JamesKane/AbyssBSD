// SPDX-License-Identifier: BSD-2-Clause

import Foundation
@_spi(Otorongo) import OtoIPC

/// What the picture and the golden show.
package enum BannerScenes {
    package static func posts(named name: String) -> [NotificationWire.Post]? {
        let stripes = (0..<16 * 16).flatMap { i -> [UInt8] in
            let x = i % 16, y = i / 16
            return (x + y) % 4 < 2 ? [0x20, 0x60, 0xE0, 0xFF] : [0x10, 0x30, 0x70, 0xFF]
        }
        let one = NotificationWire.Post(id: 1, app: "Mail", summary: "New mail from Ada",
                                        body: "Notes on the Analytical Engine are ready for your review.",
                                        icon: "mail-unread",
                                        actions: [.init(key: "default", label: ""), .init(key: "open", label: "Open"),
                                                  .init(key: "later", label: "Later")], expire: 5000)
        switch name {
        case "one":
            return [one]
        case "stack":
            let urgent = NotificationWire.Post(
                id: 2, app: "Backup", summary: "Backup failed",
                body: "The volume \"Time Capsule\" is full. Free some space, or choose another disk in Backup's "
                    + "preferences, and the next run will start by itself at midnight.",
                urgency: .critical, actions: [.init(key: "prefs", label: "Preferences")])
            let plain = NotificationWire.Post(id: 3, app: "Updates", summary: "Download finished",
                                              image: .init(width: 16, height: 16, pixels: stripes), expire: 5000)
            return [one, urgent, plain]
        default:
            return nil
        }
    }
}
