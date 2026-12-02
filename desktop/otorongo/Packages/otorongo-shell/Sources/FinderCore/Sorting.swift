// SPDX-License-Identifier: BSD-2-Clause
//
// The order a window's things are in: by name as a person reads it (case
// aside, numbers by their value), or by date, size or kind with the name to
// settle a tie.

package enum SortKey: String, Sendable, CaseIterable {
    case name, modified, size, kind
}

package struct SortOrder: Equatable, Sendable {
    package var key: SortKey
    package var ascending: Bool

    package init(_ key: SortKey = .name, ascending: Bool = true) {
        self.key = key
        self.ascending = ascending
    }

    package func sorted(_ items: [FileItem]) -> [FileItem] {
        items.sorted { a, b in
            let order = compare(a, b)
            if order != 0 { return ascending ? order < 0 : order > 0 }
            // Ties go by name, upward, and at last by the bytes, so that a
            // listing always comes out the same way.
            let names = Self.compareNames(a.displayName, b.displayName)
            if names != 0 { return names < 0 }
            return a.path.bytes.lexicographicallyPrecedes(b.path.bytes)
        }
    }

    private func compare(_ a: FileItem, _ b: FileItem) -> Int {
        switch key {
        case .name: Self.compareNames(a.displayName, b.displayName)
        // Newest first is a date column's way up (the Finder's).
        case .modified: Self.sign(b.modified, a.modified)
        case .size: Self.sign(b.size ?? -1, a.size ?? -1)
        case .kind: Self.compareNames(Words.kind(a), Words.kind(b))
        }
    }

    private static func sign<T: Comparable>(_ a: T, _ b: T) -> Int { a < b ? -1 : a > b ? 1 : 0 }

    /// Letters without regard to case; runs of digits by their value.
    package static func compareNames(_ a: String, _ b: String) -> Int {
        var x = Array(a.lowercased().unicodeScalars)[...], y = Array(b.lowercased().unicodeScalars)[...]
        func isDigit(_ s: Unicode.Scalar) -> Bool { s.value >= 48 && s.value <= 57 }
        while let c = x.first, let d = y.first {
            if isDigit(c), isDigit(d) {
                let m = x.prefix(while: isDigit), n = y.prefix(while: isDigit)
                // By value however long: the longer of two without their
                // leading zeros is the greater.
                let p = m.drop { $0 == "0" }, q = n.drop { $0 == "0" }
                if p.count != q.count { return sign(p.count, q.count) }
                for (i, j) in zip(p, q) where i != j { return sign(i.value, j.value) }
                x = x.dropFirst(m.count)
                y = y.dropFirst(n.count)
            } else {
                if c != d { return sign(c.value, d.value) }
                x = x.dropFirst()
                y = y.dropFirst()
            }
        }
        return sign(x.count, y.count)
    }
}
