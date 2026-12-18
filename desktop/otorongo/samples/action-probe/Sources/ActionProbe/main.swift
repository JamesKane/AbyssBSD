// SPDX-License-Identifier: BSD-2-Clause
//
// The two-SDK action shim on a plain NSObject controller (PHASE3 P3.0b):
// `@IBAction` declares, `Selector("…")` names, `@Responder` marks the class.
// Only Jaguar-era API: NSButton(frame:), title, target, action,
// performClick(_:), NSApplication.sendAction(_:to:from:), respondsToSelector:.

import AppKit
import OtorongoActions

@Responder
final class Converter: NSObject {
    var calls: [String] = []
    @IBAction func convert(_ sender: Any?) { calls.append("convert: from \(sender.map { String(describing: type(of: $0)) } ?? "nil")") }
    @IBAction func revert(sender: Any?) { calls.append("revertWithSender:") }
}

@MainActor func probe() -> Int32 {
    _ = NSApplication.shared
    let controller = Converter()
    let button = NSButton(frame: NSRect(x: 0, y: 0, width: 96, height: 32))
    button.title = "Convert"
    button.target = controller
    button.action = Selector("convert:")

    button.performClick(nil)
    let viaClick = controller.calls.count == 1

    print("performClick reached convert:        \(viaClick)")
    let viaApp = NSApp.sendAction(Selector("convert:"), to: controller, from: button)
    print("sendAction convert:                  \(viaApp)")
    let labelled = NSApp.sendAction(Selector("revertWithSender:"), to: controller, from: button)
    print("sendAction revertWithSender:         \(labelled)")
    // An explicit target is sent the message unchecked (an unknown selector
    // raises), so the negative cases ask first, or go to the responder chain
    // with a nil target, where AppKit returns false when nothing handles it.
    let answers = controller.responds(to: Selector("convert:")) && !controller.responds(to: Selector(("nothing:")))
    print("responds(to:) convert: yes, nothing: no \(answers)")
    let unhandled = !NSApp.sendAction(Selector(("nothing:")), to: nil, from: button)
    print("nil-target nothing: returns false    \(unhandled)")
    print("calls: \(controller.calls)")
    let ok = viaClick && viaApp && labelled && answers && unhandled && controller.calls.count == 3
    print(ok ? "PROBE OK" : "PROBE FAILED")
    return ok ? 0 : 1
}

exit(MainActor.assumeIsolated { probe() })
