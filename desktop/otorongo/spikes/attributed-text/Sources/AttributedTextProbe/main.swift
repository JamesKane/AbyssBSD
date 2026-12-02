// SPDX-License-Identifier: BSD-2-Clause
// Phase 5 spike (P5.0a). Each probe prints PASS/FAIL/INFO lines; nothing here
// is production code. No probe spins a run loop (FreeBSD toolchain spins).

import Foundation

nonisolated(unsafe) var failures = 0
func report(_ name: String, _ ok: Bool, _ detail: String = "") {
    defer { fflush(nil) }
    print("\(ok ? "PASS" : "FAIL")  \(name)\(detail.isEmpty ? "" : "  — \(detail)")")
    if !ok { failures += 1 }
}
func info(_ name: String, _ detail: String) { print("INFO  \(name)  — \(detail)") }

// AppKit-style keys and values: our own types as attribute values.
extension NSAttributedString.Key {
    static let font = NSAttributedString.Key("NSFont")
    static let paragraphStyle = NSAttributedString.Key("NSParagraphStyle")
    static let foregroundColor = NSAttributedString.Key("NSColor")
    static let underline = NSAttributedString.Key("NSUnderline")
}

/// Foundation-native stand-in for an AppKit value object (see attributed-text-crash for why).
func VN(_ n: Int) -> NSNumber { NSNumber(value: n) }

// 1. Construction and reading
do {
    let f = VN(12)
    let s = NSAttributedString(string: "Hello", attributes: [.font: f])
    var r = NSRange()
    let a = s.attributes(at: 2, effectiveRange: &r)
    report("init(string:attributes:) keeps a custom-keyed object", (a[.font] as? NSNumber) === f)
    report("effectiveRange spans the string", r == NSRange(location: 0, length: 5), "\(r)")
    report("length is UTF-16", NSAttributedString(string: "a😀é").length == 4, "\(NSAttributedString(string: "a😀é").length)")
}

// 2. Mutation: the primitives
do {
    let m = NSMutableAttributedString(string: "Hello world")
    m.addAttribute(.font, value: VN(12), range: NSRange(location: 0, length: 5))
    m.addAttribute(.font, value: VN(14), range: NSRange(location: 6, length: 5))
    var r = NSRange()
    _ = m.attributes(at: 0, effectiveRange: &r)
    report("two runs: first", r == NSRange(location: 0, length: 5), "\(r)")
    _ = m.attributes(at: 5, effectiveRange: &r)
    report("two runs: the gap has none", r == NSRange(location: 5, length: 1), "\(r)")
    m.replaceCharacters(in: NSRange(location: 5, length: 1), with: ", ")
    report("replaceCharacters", m.string == "Hello, world", m.string)
    m.insert(NSAttributedString(string: "!!", attributes: [.underline: 1]), at: 12)
    report("insert at end", m.string == "Hello, world!!")
    m.deleteCharacters(in: NSRange(location: 5, length: 1))
    report("deleteCharacters", m.string == "Hello world!!", m.string)
    m.append(NSAttributedString(string: "?"))
    report("append", m.string == "Hello world!!?")
    m.setAttributes([.underline: 2], range: NSRange(location: 0, length: 1))
    let a0 = m.attributes(at: 0, effectiveRange: nil)
    report("setAttributes replaces", a0[.font] == nil && (a0[.underline] as? Int) == 2)
    m.removeAttribute(.underline, range: NSRange(location: 0, length: m.length))
    report("removeAttribute", m.attribute(.underline, at: 0, effectiveRange: nil) == nil)
    let sub = m.attributedSubstring(from: NSRange(location: 6, length: 5))
    report("attributedSubstring keeps attributes",
           sub.string == "world" && (sub.attribute(.font, at: 0, effectiveRange: nil) as? NSNumber)?.intValue == 14)
    m.beginEditing(); m.addAttribute(.underline, value: 1, range: NSRange(location: 0, length: 2)); m.endEditing()
    report("beginEditing/endEditing exist and run", true)
}

// 3. Run coalescing depends on equality of values
do {
    let m = NSMutableAttributedString(string: "abcdef")
    m.addAttribute(.font, value: VN(9), range: NSRange(location: 0, length: 3))
    m.addAttribute(.font, value: VN(9), range: NSRange(location: 3, length: 3))
    var r = NSRange()
    _ = m.attributes(at: 0, effectiveRange: &r)
    report("equal (isEqual) values coalesce into one effectiveRange", r.length == 6, "\(r)")
    var lr = NSRange()
    _ = m.attribute(.font, at: 0, longestEffectiveRange: &lr, in: NSRange(location: 0, length: 6))
    report("longestEffectiveRange on equal values", lr.length == 6, "\(lr)")

    let shared = NSObject()
    let q = NSMutableAttributedString(string: "abcdef")
    q.addAttribute(.font, value: shared, range: NSRange(location: 0, length: 3))
    q.addAttribute(.font, value: shared, range: NSRange(location: 3, length: 3))
    _ = q.attributes(at: 0, effectiveRange: &r)
    report("same instance coalesces", r.length == 6, "\(r)")
}

// 4. Enumeration
do {
    let m = NSMutableAttributedString(string: "aabbcc")
    m.addAttribute(.font, value: VN(1), range: NSRange(location: 0, length: 2))
    m.addAttribute(.font, value: VN(2), range: NSRange(location: 2, length: 2))
    var seen: [NSRange] = []
    m.enumerateAttribute(.font, in: NSRange(location: 0, length: 6), options: []) { v, r, _ in seen.append(r) }
    report("enumerateAttribute forward runs", seen == [NSRange(location: 0, length: 2), NSRange(location: 2, length: 2), NSRange(location: 4, length: 2)], "\(seen)")
    seen = []
    m.enumerateAttribute(.font, in: NSRange(location: 0, length: 6), options: .reverse) { v, r, _ in seen.append(r) }
    report("enumerateAttribute reverse", seen.first == NSRange(location: 4, length: 2), "\(seen)")
    var n = 0
    m.enumerateAttributes(in: NSRange(location: 0, length: 6), options: []) { _, _, stop in n += 1; if n == 2 { stop.pointee = true } }
    report("enumerateAttributes honours stop", n == 2, "\(n)")
}

// 5. Copy and equality
do {
    let m = NSMutableAttributedString(string: "abc", attributes: [.font: VN(3)])
    let c = m.copy() as? NSAttributedString
    let mc = m.mutableCopy() as? NSMutableAttributedString
    report("copy / mutableCopy", c != nil && mc != nil)
    mc?.append(NSAttributedString(string: "d"))
    report("mutableCopy is independent", m.string == "abc" && mc?.string == "abcd")
    report("isEqual(to:) with equal attributes", c?.isEqual(to: m) == true)
    let d = NSAttributedString(string: "abc", attributes: [.font: VN(4)])
    report("isEqual(to:) differs on attributes", d.isEqual(to: m) == false)
}

// 6. Subclassing: what NSTextStorage needs
final class Storage: NSMutableAttributedString {
    nonisolated(unsafe) static var log: [String] = []
    private let backing = NSMutableAttributedString(string: "")
    override var string: String { backing.string }
    override func attributes(at location: Int, effectiveRange range: NSRangePointer?) -> [NSAttributedString.Key: Any] {
        backing.attributes(at: location, effectiveRange: range)
    }
    override func replaceCharacters(in range: NSRange, with str: String) {
        Storage.log.append("replace"); backing.replaceCharacters(in: range, with: str)
    }
    override func setAttributes(_ attrs: [NSAttributedString.Key: Any]?, range: NSRange) {
        Storage.log.append("set"); backing.setAttributes(attrs, range: range)
    }
}
do {
    let s = Storage(string: "")
    report("subclass: string primitive", s.string == "")
    s.replaceCharacters(in: NSRange(location: 0, length: 0), with: "hello")
    report("subclass: replaceCharacters reaches the override", s.string == "hello")
    Storage.log = []
    s.append(NSAttributedString(string: " there", attributes: [.font: VN(5)]))
    report("subclass: append goes through the primitives", s.string == "hello there" && !Storage.log.isEmpty, "\(Storage.log)")
    Storage.log = []
    s.addAttribute(.font, value: VN(6), range: NSRange(location: 0, length: 2))
    report("subclass: addAttribute goes through setAttributes", Storage.log.contains("set") && s.attribute(.font, at: 0, effectiveRange: nil) != nil, "\(Storage.log)")
    Storage.log = []
    s.deleteCharacters(in: NSRange(location: 0, length: 1))
    report("subclass: deleteCharacters goes through replaceCharacters", Storage.log.contains("replace") && s.string == "ello there", "\(Storage.log)")
    Storage.log = []
    s.insert(NSAttributedString(string: "X"), at: 0)
    report("subclass: insert goes through the primitives", s.string.hasPrefix("X") && !Storage.log.isEmpty, "\(Storage.log)")
    Storage.log = []
    s.replaceCharacters(in: NSRange(location: 0, length: 1), with: NSAttributedString(string: "Y", attributes: [.font: VN(7)]))
    report("subclass: replaceCharacters(with: NSAttributedString)", s.string.hasPrefix("Y") && !Storage.log.isEmpty, "\(Storage.log)")
    let c = s.attributedSubstring(from: NSRange(location: 0, length: 3))
    report("subclass: attributedSubstring", c.length == 3)
}

// 7. Ranges and strings
do {
    let str = "a😀e\u{301}b"
    let ns = NSAttributedString(string: str)
    let r = NSRange(location: 1, length: 2)
    let sr = Range(r, in: ns.string)
    report("NSRange → Range<String.Index> for an emoji", sr.map { String(ns.string[$0]) == "😀" } ?? false)
    report("Range → NSRange round trip", sr.map { NSRange($0, in: ns.string) == r } ?? false)
    info("grapheme count vs UTF-16 length", "\(str.count) vs \(ns.length)")
    let ma = NSMutableAttributedString(string: "x")
    ma.replaceCharacters(in: NSRange(location: 0, length: 1), with: "\u{1F600}\u{1F600}")
    report("UTF-16 length after insert", ma.length == 4, "\(ma.length)")
}

// 8. Swift's AttributedString bridge: `AttributedString(ns, including:)` does
// not compile on Linux 6.3.1 ("extra argument 'including'"). AppKit does not
// need it; the text system stays on NSAttributedString.
info("AttributedString(NSAttributedString, including:)", "absent on Linux 6.3.1: not needed")

// 9. UndoManager: not in this Foundation (the compiler says "cannot find
// 'UndoManager' in scope" on Linux 6.3.1). NSUndoManager is therefore ours to
// write, in AppKit or a lower package; the probe records only the absence.
info("UndoManager", "absent from swift-corelibs-foundation: AppKit must provide it")

// 10. Size
do {
    let t0 = Date()
    let m = NSMutableAttributedString(string: "")
    for i in 0..<2000 {
        m.append(NSAttributedString(string: "word\(i) ", attributes: [.font: VN(i % 7), .underline: i % 3]))
    }
    let tBuild = Date().timeIntervalSince(t0)
    let t1 = Date()
    var runs = 0
    var loc = 0
    while loc < m.length { var r = NSRange(); _ = m.attributes(at: loc, effectiveRange: &r); loc = NSMaxRange(r); runs += 1 }
    let tWalk = Date().timeIntervalSince(t1)
    let t2 = Date()
    for i in 0..<200 { m.replaceCharacters(in: NSRange(location: i * 20, length: 1), with: "Z") }
    let tEdit = Date().timeIntervalSince(t2)
    info("2000 appends, \(m.length) UTF-16 units", String(format: "build %.3fs, walk %d runs %.3fs, 200 edits %.3fs", tBuild, runs, tWalk, tEdit))
    report("a 2000-run string builds, walks and edits in under 1 s", tBuild + tWalk + tEdit < 1.0)
}

#if os(FreeBSD)
info("platform", "FreeBSD")
#elseif os(Linux)
info("platform", "Linux")
#endif
print(failures == 0 ? "ALL PASS" : "\(failures) FAILED")
exit(failures == 0 ? 0 : 1)
