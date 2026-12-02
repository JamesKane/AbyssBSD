// SPDX-License-Identifier: BSD-2-Clause
// Both imports at once: ambiguous (the result). Drop the Foundation import,
// and re-export it from Kit, to see the one case that builds.
import Foundation
import Kit

func check(_ name: String, _ ok: Bool) { print("\(ok ? "PASS" : "FAIL")  \(name)"); if !ok { failures += 1 } }
nonisolated(unsafe) var failures = 0

let a = NSAttributedString(string: "x")
check("NSAttributedString is ours", a.origin == "ours")
let m = NSMutableAttributedString(string: "x")
check("NSMutableAttributedString is ours", m.origin == "ours (mutable)")
let k = NSAttributedString.Key("k")
check("NSAttributedString.Key is ours", k.rawValue == "k")
check("UndoManager is ours", UndoManager().origin == "ours")
func take(_ s: NSAttributedString) -> String { s.origin }
check("an argument typed NSAttributedString takes ours", take(m) == "ours (mutable)")
exit(failures == 0 ? 0 : 1)
