// SPDX-License-Identifier: BSD-2-Clause
//
// What the Finder writes about files, as Jaguar's windows do (filemanager-1
// to -4 and trashcan): dates, sizes, kinds and the status bar's line.
//
// **Unverified** (no reference shows them): "Yesterday", a size of nothing,
// sizes in bytes and megabytes, every kind's word (the Kind column is cut
// off in filemanager-3), and a cut listing's line.

import Foundation

package enum Words {
    /// "Today, 8:03 AM", "7/29/02, 1:23 AM" (filemanager-3, -4).
    package static func date(_ seconds: Int64, now: Date, calendar: Calendar) -> String {
        let date = Date(timeIntervalSince1970: TimeInterval(seconds))
        let parts = calendar.dateComponents([.year, .month, .day, .hour, .minute], from: date)
        let hour = parts.hour ?? 0, minute = parts.minute ?? 0
        let clock = "\((hour + 11) % 12 + 1):\(two(minute)) \(hour < 12 ? "AM" : "PM")"
        if calendar.isDate(date, inSameDayAs: now) { return "Today, \(clock)" }
        if let yesterday = calendar.date(byAdding: .day, value: -1, to: now),
           calendar.isDate(date, inSameDayAs: yesterday) {
            return "Yesterday, \(clock)"
        }
        let year = ((parts.year ?? 0) % 100 + 100) % 100
        return "\(parts.month ?? 0)/\(parts.day ?? 0)/\(two(year)), \(clock)"
    }

    private static func two(_ n: Int) -> String { n < 10 ? "0\(n)" : "\(n)" }

    /// A file's size: "--" for what isn't counted, kilobytes of 1,024 bytes
    /// rounded up ("4 KB", filemanager-4), then megabytes and gigabytes.
    package static func size(_ bytes: Int64?) -> String {
        guard let bytes else { return "--" }
        if bytes <= 0 { return "Zero KB" }
        let kilobytes = bytes / 1024 + (bytes % 1024 == 0 ? 0 : 1)
        if kilobytes < 1000 { return "\(kilobytes) KB" }
        return large(bytes, megabyteDigits: 1)
    }

    /// "1.01 GB" (filemanager-2).
    private static func large(_ bytes: Int64, megabyteDigits: Int) -> String {
        let megabytes = Double(bytes) / 1_048_576
        if megabytes < 1000 { return "\(decimal(megabytes, megabyteDigits)) MB" }
        return "\(decimal(megabytes / 1024, 2)) GB"
    }

    private static func decimal(_ value: Double, _ digits: Int) -> String {
        String(format: "%.\(digits)f", value)
    }

    package static func kind(_ item: FileItem) -> String {
        if item.isAlias { return "Alias" }
        switch item.kind {
        case .folder: return "Folder"
        case .application: return "Application"
        case .package: return "Package"
        case .document: return "Document"
        case .special: return "Special File"
        }
    }

    /// The status bar: "21 items, 1.01 GB available" (filemanager-2), or the
    /// count alone where no space is told (filemanager-1, trashcan).
    package static func status(count: Int, free: Int64?, isCut: Bool = false, selected: Int = 0) -> String {
        // "1 of 21 items selected" (filemanager-7, the column view's).
        var line = selected > 0 ? "\(selected) of \(count) item\(count == 1 ? "" : "s") selected"
            : isCut ? "first \(count) items" : count == 1 ? "1 item" : "\(count) items"
        if let free {
            let room = free < 1_048_576 ? "\(max(0, free) / 1024) KB" : large(free, megabyteDigits: 1)
            line += ", \(room) available"
        }
        return line
    }
}
