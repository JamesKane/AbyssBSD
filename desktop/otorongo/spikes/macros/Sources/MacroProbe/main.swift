// SPDX-License-Identifier: BSD-2-Clause
import ActionKit
import Foundation

@Responder
final class Controller: NSObject {
    var log: [String] = []
    @IBAction func convert(_ sender: Any?) { log.append("convert") }
    @IBAction func clearAll(_ sender: Any?) { log.append("clear") }
    func notAnAction() {}
}
#if !canImport(ObjectiveC)
extension Controller: ActionTable {}
#endif

let c = Controller()
// The portable spelling: Selector("name:") (valid on Apple too, which warns to prefer #selector).
let ok1 = sendAction(Selector("convert:"), to: c, from: nil)
let ok2 = sendAction("clearAll:", to: c, from: nil)
let ok3 = sendAction("notAnAction", to: c, from: nil)
print(ok1 && ok2 && !ok3 && c.log == ["convert", "clear"] ? "PASS macro action table" : "FAIL \(ok1) \(ok2) \(ok3) \(c.log)")
print("selectors: \(Controller._otoActions.keys.map(\.name).sorted())")
