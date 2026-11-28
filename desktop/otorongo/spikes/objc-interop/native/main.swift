// Native smoke test: target-action and delegate through the selector table.
@MainActor final class Controller: NSObject, NSWindowDelegate {
  var clicks = 0
  @IBAction func buttonPressed(_ sender: Any?) { clicks += 1 }
  func windowShouldClose(_ sender: NSWindow) -> Bool { true }
  override class func _registerActions(_ t: inout ActionTable) {
    t["buttonPressed:"] = { ($0 as! Controller).buttonPressed($1) }
  }
}
let w = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 400, height: 300),
                 styleMask: [.titled, .closable], backing: 2, defer: false)
let c = Controller()
w.delegate = c
let b = NSButton(frame: NSRect(x: 10, y: 10, width: 80, height: 20))
b.target = c
b.action = Selector("buttonPressed:")       // spelled the same on a Mac
b.performClick(nil)
b.performClick(nil)
print("clicks:", c.clicks, "responds performClose:", w.responds(to: "performClose:"))
w.perform("performClose:", with: nil as Any?)
print("visible after performClose:", w.isVisible)
