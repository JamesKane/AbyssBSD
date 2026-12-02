// SPDX-License-Identifier: BSD-2-Clause
//
// What type a document is, and which application opens it (PHASE4 S5.6).
//
// A type is told from the file name's extension alone, by this table of our
// own (the names are the registered media types, or the usual ones). No file
// is opened to guess, so one with no extension it knows has no type, and
// nothing opens it. Desktop entries say which types they open (`MimeType`);
// a bundle says in `CFBundleDocumentTypes`, by extension or media type.

package enum DocumentTypes {
    private static let byExtension: [String: String] = [
        "txt": "text/plain", "text": "text/plain", "log": "text/plain", "conf": "text/plain",
        "ini": "text/plain", "md": "text/markdown", "markdown": "text/markdown",
        "c": "text/x-csrc", "h": "text/x-chdr", "cpp": "text/x-c++src", "cc": "text/x-c++src",
        "hpp": "text/x-c++hdr", "m": "text/x-objcsrc", "swift": "text/x-swift", "rs": "text/rust",
        "py": "text/x-python", "sh": "application/x-shellscript", "pl": "application/x-perl",
        "rb": "application/x-ruby", "java": "text/x-java", "js": "application/javascript",
        "json": "application/json", "xml": "application/xml", "plist": "application/xml",
        "yaml": "application/x-yaml", "yml": "application/x-yaml", "toml": "application/toml",
        "html": "text/html", "htm": "text/html", "css": "text/css", "csv": "text/csv",
        "diff": "text/x-patch", "patch": "text/x-patch",
        "pdf": "application/pdf", "ps": "application/postscript", "rtf": "application/rtf",
        "png": "image/png", "jpg": "image/jpeg", "jpeg": "image/jpeg", "gif": "image/gif",
        "tif": "image/tiff", "tiff": "image/tiff", "bmp": "image/bmp", "webp": "image/webp",
        "svg": "image/svg+xml",
        "mp3": "audio/mpeg", "flac": "audio/flac", "ogg": "audio/ogg", "wav": "audio/x-wav",
        "m4a": "audio/mp4", "mp4": "video/mp4", "mkv": "video/x-matroska", "webm": "video/webm",
        "mov": "video/quicktime", "avi": "video/x-msvideo",
        "zip": "application/zip", "tar": "application/x-tar", "gz": "application/gzip",
        "xz": "application/x-xz", "bz2": "application/x-bzip2", "7z": "application/x-7z-compressed",
    ]

    /// Source and settings that are text to read, whatever their type's name
    /// begins with.
    private static let readable: Set<String> = [
        "application/x-shellscript", "application/x-perl", "application/x-ruby", "application/javascript",
        "application/json", "application/xml", "application/x-yaml", "application/toml",
    ]

    /// The file name's extension, in lower case; "" with none.
    package static func suffix(of path: String) -> String {
        let name = path.split(separator: "/").last ?? ""
        guard let dot = name.lastIndex(of: "."), dot != name.startIndex else { return "" }
        return String(name[name.index(after: dot)...]).lowercased()
    }

    package static func type(of path: String) -> String? { byExtension[suffix(of: path)] }

    /// The types to look for an application by, best first: the file's, and
    /// for what is text to read, plain text.
    package static func types(of path: String) -> [String] {
        guard let type = type(of: path) else { return [] }
        let isText = type.hasPrefix("text/") || readable.contains(type)
        return isText && type != "text/plain" ? [type, "text/plain"] : [type]
    }
}

extension ApplicationIndex {
    /// The application that opens the file at `path`: a bundle that says it
    /// does, before a port's entry; among those, by the type that fits best,
    /// and then the order found.
    package func application(opening path: String) -> Application? {
        let suffix = DocumentTypes.suffix(of: path)
        let types = DocumentTypes.types(of: path)
        func bundle() -> Application? {
            guard !suffix.isEmpty else { return nil }
            if let by = applications.first(where: { $0.documentExtensions.contains(suffix) }) { return by }
            return nil
        }
        if let found = bundle() { return found }
        for type in types {
            let handlers = applications.filter { $0.documentTypes.contains(type) }
            if let native = handlers.first(where: { $0.path.hasSuffix(".app") }) { return native }
            if let port = handlers.first { return port }
        }
        return nil
    }

    /// The application that says it opens URLs of `scheme`
    /// (`x-scheme-handler/<scheme>`): a bundle before a port's entry.
    package func application(handlingScheme scheme: String) -> Application? {
        let type = "x-scheme-handler/" + scheme
        let handlers = applications.filter { $0.documentTypes.contains(type) }
        return handlers.first(where: { $0.path.hasSuffix(".app") }) ?? handlers.first
    }
}
