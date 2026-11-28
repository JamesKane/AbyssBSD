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
w.contentView?.addSubview(b)
b.performClick(nil)
b.performClick(nil)
print("subviews:", w.contentView?.subviews.count ?? -1, "button's next responder is the content view:",
      b.nextResponder === w.contentView)
print("clicks:", c.clicks, "responds performClose:", w.responds(to: "performClose:"))
// A target without the action is skipped, as sendAction:to:from: returns NO.
b.action = Selector("noSuchAction:")
b.performClick(nil)
print("clicks after an unknown action:", c.clicks)
w.perform("performClose:", with: nil as Any?)
print("visible after performClose:", w.isVisible)
