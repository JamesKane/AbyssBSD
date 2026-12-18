// SPDX-License-Identifier: BSD-2-Clause
import Foundation
extension NSAttributedString.Key { static let k = NSAttributedString.Key("K") }
final class Plain: NSObject, @unchecked Sendable { let n: Int; init(_ n: Int) { self.n = n } }
final class Valued: NSObject, @unchecked Sendable {
    let n: Int; init(_ n: Int) { self.n = n }
    override func isEqual(_ o: Any?) -> Bool { (o as? Valued)?.n == n }
    override var hash: Int { n }
}
class Loose: NSObject { let n: Int; init(_ n: Int) { self.n = n }
    override func isEqual(_ o: Any?) -> Bool { (o as? Loose)?.n == n }
    override var hash: Int { n } }
class DateBase: NSDate, @unchecked Sendable { let n: Int
    init(_ n: Int) { self.n = n; super.init(timeIntervalSinceReferenceDate: 0) }
    required init?(coder: NSCoder) { fatalError() }
    required init(timeIntervalSinceReferenceDate ti: TimeInterval) { n = 0; super.init(timeIntervalSinceReferenceDate: ti) }
    override func isEqual(_ o: Any?) -> Bool { (o as? DateBase)?.n == n }
    override var hash: Int { n } }
struct SV: Equatable, Hashable { var n: Int }
func two(_ a: Any, _ b: Any) {
    let m = NSMutableAttributedString(string: "abcdef")
    m.addAttribute(.k, value: a, range: NSRange(location: 0, length: 3))
    m.addAttribute(.k, value: b, range: NSRange(location: 3, length: 3))
    var r = NSRange(); _ = m.attributes(at: 0, effectiveRange: &r)
    print("ok, first run length \(r.length)")
}
switch CommandLine.arguments.dropFirst().first ?? "" {
case "int": two(1, 1)
case "str": two("a", "a")
case "num": two(NSNumber(value: 1), NSNumber(value: 1))
case "plainsame": let p = Plain(1); two(p, p)
case "plaindiff": two(Plain(1), Plain(1))
case "valuedsame": let p = Valued(1); two(p, p)
case "valueddiff": two(Valued(1), Valued(1))
case "valueddiffn": two(Valued(1), Valued(2))
case "structdiff": two(SV(n: 1), SV(n: 1))
case "nsdate": two(NSDate(timeIntervalSince1970: 1), NSDate(timeIntervalSince1970: 1))
case "loosediff": two(Loose(1), Loose(1))
case "nsobject": two(NSObject(), NSObject())
case "nsvalue": two(NSValue(range: NSRange(location: 1, length: 1)), NSValue(range: NSRange(location: 1, length: 1)))
case "nsarray": two(NSArray(array: [1]), NSArray(array: [1]))
case "nsurl": two(NSURL(string: "http://a")!, NSURL(string: "http://a")!)
case "datebase": two(DateBase(1), DateBase(1))
case "datebasen": two(DateBase(1), DateBase(2))
default: print("?")
}
