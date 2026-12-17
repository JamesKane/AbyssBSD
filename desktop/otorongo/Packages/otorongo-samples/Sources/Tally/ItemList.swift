// SPDX-License-Identifier: BSD-2-Clause
//
// Tally's model and its file format, with no window: a list of named
// counts, saved as a small JSON file. Written for Otorongo's samples
// (PHASE7 S6); not derived from any Apple sample code.
//
// File format (`.tally`, UTF-8 JSON):
//   {"format":"org.otorongo.samples.tally","items":[{"name":"Apples","quantity":3}],"version":1}

import Foundation

struct Item: Codable, Equatable {
    var name: String
    var quantity: Int
}

enum TallyError: Error, Equatable, CustomStringConvertible {
    case notATallyFile
    case newerVersion(Int)

    var description: String {
        switch self {
        case .notATallyFile: "The file is not a Tally list."
        case .newerVersion(let v): "The file was made by a newer version of Tally (format \(v))."
        }
    }
}

// What a document shows the person when a read or write fails.
extension TallyError: LocalizedError {
    var errorDescription: String? { description }
}

struct ItemList: Equatable {
    static let formatName = "org.otorongo.samples.tally"
    static let currentVersion = 1

    var items: [Item] = []

    private struct File: Codable {
        var format: String
        var version: Int
        var items: [Item]
    }

    init(items: [Item] = []) { self.items = items }

    /// Parses the file's bytes. A different `format` or an unreadable body is
    /// "not a Tally list"; a higher `version` is said so.
    init(decoding data: Data) throws {
        let file: File
        do { file = try JSONDecoder().decode(File.self, from: data) } catch { throw TallyError.notATallyFile }
        guard file.format == Self.formatName else { throw TallyError.notATallyFile }
        guard file.version <= Self.currentVersion else { throw TallyError.newerVersion(file.version) }
        items = file.items
    }

    /// The file's bytes; keys sorted, so equal lists make equal files.
    func encoded() throws -> Data {
        let encoder = JSONEncoder()
        encoder.outputFormatting = [.sortedKeys]
        return try encoder.encode(File(format: Self.formatName, version: Self.currentVersion, items: items))
    }

    var totalQuantity: Int { items.reduce(0) { $0 + $1.quantity } }

    /// Put `item` at `index` (clamped to the end).
    mutating func insert(_ item: Item, at index: Int) {
        items.insert(item, at: max(0, min(index, items.count)))
    }

    /// Take the rows out; what was removed, with each row's index, in ascending order.
    mutating func remove(rows: IndexSet) -> [(row: Int, item: Item)] {
        let gone = rows.filter { $0 >= 0 && $0 < items.count }.map { (row: $0, item: items[$0]) }
        for entry in gone.reversed() { items.remove(at: entry.row) }
        return gone
    }
}

/// A line in the file `OTO_TALLY_TRACE` names, when it names one: how a
/// smoke script sees what the app did.
func trace(_ line: String) {
    guard let path = ProcessInfo.processInfo.environment["OTO_TALLY_TRACE"] else { return }
    if !FileManager.default.fileExists(atPath: path) { _ = FileManager.default.createFile(atPath: path, contents: nil) }
    guard let handle = FileHandle(forWritingAtPath: path) else { return }
    handle.seekToEndOfFile()
    handle.write(Data((line + "\n").utf8))
    try? handle.close()
}
