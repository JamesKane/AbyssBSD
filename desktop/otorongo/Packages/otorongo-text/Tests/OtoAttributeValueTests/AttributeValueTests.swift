// SPDX-License-Identifier: BSD-2-Clause
//
// The reason the base class exists: Foundation's attributed string crashes on
// Swift values that don't have it (spike P5.0a, spikes/attributed-text-crash),
// and takes these.

import Testing
import Foundation
import OtoAttributeValue

private final class Size: OtoAttributeValue, @unchecked Sendable {
    let n: Int
    init(_ n: Int) { self.n = n; super.init() }
    required init(timeIntervalSinceReferenceDate ti: TimeInterval) { fatalError() }
    required init?(coder: NSCoder) { fatalError() }
    override func isEqual(_ o: Any?) -> Bool { (o as? Size)?.n == n }
    override var hash: Int { n }
}

private extension NSAttributedString.Key { static let size = NSAttributedString.Key("Size") }

@Suite struct AttributeValueTests {
    @Test func equalValuesInNeighbouringRunsMakeOneRun() {
        let m = NSMutableAttributedString(string: "abcdef")
        m.addAttribute(.size, value: Size(9), range: NSRange(location: 0, length: 3))
        m.addAttribute(.size, value: Size(9), range: NSRange(location: 3, length: 3))
        var r = NSRange()
        _ = m.attributes(at: 0, effectiveRange: &r)
        #expect(r == NSRange(location: 0, length: 6))
    }

    @Test func differentValuesKeepTheirRuns() {
        let m = NSMutableAttributedString(string: "abcdef")
        m.addAttribute(.size, value: Size(9), range: NSRange(location: 0, length: 3))
        m.addAttribute(.size, value: Size(10), range: NSRange(location: 3, length: 3))
        var r = NSRange()
        _ = m.attributes(at: 0, effectiveRange: &r)
        #expect(r == NSRange(location: 0, length: 3))
        #expect((m.attribute(.size, at: 4, effectiveRange: nil) as? Size)?.n == 10)
    }

    @Test func aValueInManyOverlappingEdits() {
        let m = NSMutableAttributedString(string: String(repeating: "x", count: 100))
        for i in 0..<50 { m.addAttribute(.size, value: Size(i % 5), range: NSRange(location: i * 2, length: 2)) }
        m.replaceCharacters(in: NSRange(location: 10, length: 20), with: "yy")
        m.deleteCharacters(in: NSRange(location: 0, length: 5))
        #expect(m.length == 100 - 20 + 2 - 5)
        #expect(m.attribute(.size, at: 0, effectiveRange: nil) is Size)
    }

    @Test func initialisingWithAttributesKeepsTheValuesClass() {
        let v = Size(4)
        let s = NSAttributedString(string: "abc", attributes: [.size: v])
        #expect(s.attribute(.size, at: 0, effectiveRange: nil) as? Size === v, "Foundation copies the values it is given")
        let m = NSMutableAttributedString(attributedString: s)
        #expect(m.attribute(.size, at: 0, effectiveRange: nil) is Size)
        #expect((s.copy() as? NSAttributedString)?.attribute(.size, at: 0, effectiveRange: nil) is Size)
    }

    @Test func itDescribesItselfAsWhatItIsNotAsADate() {
        #expect(Size(1).description == "Size")
    }
}
