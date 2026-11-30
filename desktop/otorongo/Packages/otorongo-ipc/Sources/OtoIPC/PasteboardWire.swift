// SPDX-License-Identifier: BSD-2-Clause
//
// What a pasteboard type is called between processes (PHASE4 S4.1): the
// table from uniform type identifiers to the MIME types a Wayland selection
// offers, and `text/uri-list`. Here so that `pbs` (S4.2) uses the same one.

/// A type is known to AppKit by a uniform type identifier and to the rest of
/// the desktop by MIME types.
public enum PasteboardWire {
    public static let string = "public.utf8-plain-text"
    public static let fileURL = "public.file-url"
    public static let url = "public.url"
    public static let uriList = "text/uri-list"

    /// In the order a reader prefers them.
    private static let table: [(type: String, mimes: [String])] = [
        (string, ["text/plain;charset=utf-8", "UTF8_STRING", "text/plain"]),
        (fileURL, [uriList]),
        (url, [uriList]),
        ("public.png", ["image/png"]),
        ("public.tiff", ["image/tiff"]),
        ("com.adobe.pdf", ["application/pdf"]),
        ("public.rtf", ["text/rtf", "application/rtf"]),
        ("public.html", ["text/html"]),
    ]

    /// What X clients' selections carry that is no type of data.
    private static let notTypes: Set<String> = ["TARGETS", "TIMESTAMP", "MULTIPLE", "SAVE_TARGETS", "DELETE"]

    /// The names `type` is offered under. A type not in the table goes by
    /// its own name.
    public static func mimeTypes(for type: String) -> [String] {
        table.first { $0.type == type }?.mimes ?? [type]
    }

    /// The types a selection offering `mimes` holds: those in the table, in
    /// its order, then the rest under their own names.
    public static func types(offering mimes: [String]) -> [String] {
        let offered = Set(mimes)
        var types = table.filter { $0.mimes.contains(where: offered.contains) }.map(\.type)
        var seen = Set(table.filter { types.contains($0.type) }.flatMap(\.mimes)).union(notTypes)
        // A spelling of a known type that wasn't wanted is not a type either.
        seen.formUnion(table.flatMap(\.mimes))
        // Otorongo's mark on its own offers is no type.
        types += mimes.filter { !$0.hasPrefix("application/x-otorongo-source;") && seen.insert($0).inserted }
        return types
    }

    /// Which of the names `offered` to ask for to read `type`.
    public static func mime(for type: String, among offered: [String]) -> String? {
        mimeTypes(for: type).first(where: offered.contains)
    }

    /// `text/uri-list` (RFC 2483): a URI a line, lines ending CR LF, those
    /// beginning `#` comments. Bare LF is taken too. Parsed as bytes.
    public static func uris(inList bytes: [UInt8]) -> [String] {
        bytes.split(whereSeparator: { $0 == 0x0A || $0 == 0x0D }).compactMap { line in
            guard let first = line.first, first != UInt8(ascii: "#") else { return nil }
            // A URI is printable ASCII; anything else is not one.
            guard line.allSatisfy({ $0 > 0x20 && $0 < 0x7F }) else { return nil }
            return String(decoding: line, as: UTF8.self)
        }
    }

    public static func uriList(_ uris: [String]) -> [UInt8] {
        Array(uris.map { $0 + "\r\n" }.joined().utf8)
    }
}
