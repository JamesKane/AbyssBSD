// SPDX-License-Identifier: BSD-2-Clause
import ActionKit
import Foundation

final class Button: NSObject {}

@Responder
class Controller: Responder {
    var log: [String] = []
    @IBAction func convert(_ sender: Any?) { log.append("convert") }
    @IBAction func clearAll(_ sender: Any?) { log.append("clear") }
    @IBAction func revert(sender: Any?) { log.append("revert") }            // revertWithSender:
    @IBAction func press(_ sender: Button) { log.append("press") }           // a typed sender
    func notAnAction() {}
}

/// A subclass inherits its superclass's actions and adds its own.
@Responder
final class Sub: Controller {
    @IBAction func extra(_ sender: Any?) { log.append("extra") }
}

// The portable spelling: Selector("name:") (valid on Apple too, which warns
// to prefer #selector). The names are the ones Swift gives Objective-C.
@MainActor func probe(_ c: Controller, _ sels: [Selector]) -> [Bool] {
    sels.map { sendAction($0, to: c, from: Button()) }
}

let c = Controller()
let got = probe(c, ["convert:", "clearAll:", "revertWithSender:", "press:", "notAnAction", "extra:"])
let wantLog = ["convert", "clear", "revert", "press"]
print(got == [true, true, true, true, false, false] && c.log == wantLog
      ? "PASS macro action table" : "FAIL \(got) \(c.log)")

let s = Sub()
let inherited = probe(s, ["convert:", "extra:"])
print(inherited == [true, true] && s.log == ["convert", "extra"]
      ? "PASS inherited actions" : "FAIL inherited \(inherited) \(s.log)")

#if !canImport(ObjectiveC)
print("selectors: \(Sub._otoActions.keys.map(\.name).sorted())")
#endif
