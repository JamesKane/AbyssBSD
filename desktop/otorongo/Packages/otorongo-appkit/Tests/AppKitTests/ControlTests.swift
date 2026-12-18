// SPDX-License-Identifier: BSD-2-Clause
//
// Controls (PHASE3 P3.5): each control's states drawn by AppKit equal the
// same Appearance parts drawn directly (the parts are verified against the
// references; these tests prove AppKit lays them out the same), and their
// behaviour follows Cocoa.

import Testing
@testable @_spi(Otorongo) import AppKit
@_spi(Otorongo) import Appearance

// MARK: - Rendering helpers

func bitmap(_ w: Int, _ h: Int) -> CGContext {
    CGContext(data: nil, width: w, height: h, bitsPerComponent: 8, bytesPerRow: 0,
              space: CGColorSpace(name: CGColorSpace.sRGB)!,
              bitmapInfo: CGImageAlphaInfo.premultipliedFirst.rawValue | CGBitmapInfo.byteOrder32Little.rawValue)!
}

/// A view with no superview, drawn alone at its frame's size.
@MainActor func render(_ v: NSView) -> CGImage {
    let c = bitmap(Int(v.frame.width), Int(v.frame.height))
    v._draw(in: c)
    return c.makeImage()!
}

/// Part `name` drawn directly, filling a `w` × `h` canvas, or into `rect`
/// (y up) of it.
func renderPart(_ name: String, _ state: PartState = PartState(), _ w: Int, _ h: Int, rect: CGRect? = nil) -> CGImage {
    let c = bitmap(w, h)
    try? Appearance.drawPart(name, state: state, in: rect ?? CGRect(x: 0, y: 0, width: w, height: h), context: c)
    return c.makeImage()!
}

/// The largest difference, in levels, between two images of one size.
func worst(_ a: CGImage, _ b: CGImage) -> Int {
    guard a.width == b.width, a.height == b.height else { return 255 }
    let da = [UInt8](a.dataProvider!.data!), db = [UInt8](b.dataProvider!.data!)
    var w = 0
    for y in 0..<a.height {
        for x in 0..<a.width * 4 {
            w = max(w, abs(Int(da[y * a.bytesPerRow + x]) - Int(db[y * b.bytesPerRow + x])))
        }
    }
    return w
}

func inked(_ image: CGImage) -> Bool { [UInt8](image.dataProvider!.data!).contains { $0 != 0 } }

@MainActor @Responder
final class Target: NSObject {
    var log: [String] = []
    @IBAction func go(_ sender: Any?) { log.append("go \(type(of: sender!))") }
    @IBAction func slid(_ sender: Any?) { log.append("slid \((sender as? NSControl)?.doubleValue ?? -1)") }
}

/// A window, key, with `views` in its content view.
@MainActor func keyWindow(_ views: [NSView], size: NSSize = NSSize(width: 300, height: 200)) -> NSWindow {
    let w = window(size)
    for v in views { w.contentView?.addSubview(v) }
    w.makeKeyAndOrderFront(nil)
    return w
}

// MARK: - Drawing equals the parts

@MainActor @Suite(.serialized) struct ControlDrawingTests {
    @Test(arguments: [("", false, false), ("pressed", true, false), ("disabled", false, true)])
    func aPushButtonIsTheButtonPart(_ name: String, _ pressed: Bool, _ disabled: Bool) {
        _ = freshApp()
        let b = NSButton(frame: NSRect(x: 0, y: 0, width: 120, height: 23))
        b.title = "Screen Effects…"
        b.isEnabled = !disabled
        b.highlight(pressed)
        var s: DrawState = []
        if pressed { s.insert(.pressed) }
        if disabled { s.insert(.disabled) }
        #expect(worst(render(b), renderPart("button", PartState(s, label: "Screen Effects…"), 120, 23)) <= 1, "\(name)")
    }

    @Test func returnMakesTheDefaultButton() {
        _ = freshApp()
        let b = NSButton(frame: NSRect(x: 0, y: 0, width: 94, height: 23))
        b.title = "Shut Down"
        b.keyEquivalent = "\r"
        #expect(worst(render(b), renderPart("button.default", PartState(label: "Shut Down"), 94, 23)) <= 1)
    }

    /// A Cocoa-sized 32-pt frame centres the 23-px bezel, inset 6 at the sides.
    @Test func aTallFrameCentresTheBezel() {
        _ = freshApp()
        let b = NSButton(frame: NSRect(x: 0, y: 0, width: 96, height: 32))
        b.title = "OK"
        let want = renderPart("button", PartState(label: "OK"), 96, 32, rect: CGRect(x: 6, y: 5, width: 84, height: 23))
        #expect(worst(render(b), want) <= 1)
    }

    @Test(arguments: [(NSControl.StateValue.off.rawValue, DrawState()), (NSControl.StateValue.on.rawValue, .on),
                      (NSControl.StateValue.mixed.rawValue, .mixed)])
    func aCheckboxIsTheCheckboxPart(_ raw: Int, _ s: DrawState) {
        _ = freshApp()
        let b = NSButton(frame: NSRect(x: 0, y: 0, width: 18, height: 18))
        b.setButtonType(.switch)
        b.title = ""
        b.allowsMixedState = true
        b.state = NSControl.StateValue(rawValue: raw)
        #expect(worst(render(b), renderPart("checkbox", PartState(s), 18, 18)) <= 1)
    }

    @Test func aRadioIsTheRadioPart() {
        _ = freshApp()
        let b = NSButton(frame: NSRect(x: 0, y: 0, width: 18, height: 17))
        b.setButtonType(.radio)
        b.title = ""
        #expect(worst(render(b), renderPart("radio", PartState(), 18, 17)) <= 1)
        b.state = .on
        #expect(worst(render(b), renderPart("radio", PartState(.on), 18, 17)) <= 1)
    }

    @Test func aCheckboxTitleIsDrawnBesideTheBox() {
        _ = freshApp()
        let b = NSButton(frame: NSRect(x: 0, y: 0, width: 140, height: 18))
        b.setButtonType(.switch)
        b.title = "Show volume in menu bar"
        let img = render(b)
        let data = [UInt8](img.dataProvider!.data!)
        // Ink right of the box (x ≥ 22), where the title goes.
        var ink = false
        for y in 0..<18 { for x in 24..<140 where data[y * img.bytesPerRow + x * 4 + 3] > 100 { ink = true } }
        #expect(ink)
    }

    @Test func aTextFieldIsTheTextFieldPart() {
        _ = freshApp()
        let f = NSTextField(frame: NSRect(x: 0, y: 0, width: 45, height: 23))
        f.stringValue = "12"
        #expect(worst(render(f), renderPart("textfield", PartState(label: "12"), 45, 23)) <= 1)
    }

    @Test func aSliderIsTheSliderPart() {
        _ = freshApp()
        let s = NSSlider(frame: NSRect(x: 0, y: 0, width: 151, height: 25))
        s.numberOfTickMarks = 7
        s.doubleValue = 0.8333
        let want = renderPart("slider", PartState(parameters: ["value": 0.8333, "ticks": 1, "tickCount": 7]), 151, 25)
        #expect(worst(render(s), want) <= 1)
    }

    @Test func aSliderWithALimitLightensTheTrackBeyondIt() {
        _ = freshApp()
        let s = NSSlider(frame: NSRect(x: 0, y: 0, width: 347, height: 25))
        s.numberOfTickMarks = 16
        s.doubleValue = 0.1318
        s.limitValue = 0.2
        let want = renderPart("slider", PartState(parameters: ["value": 0.1318, "ticks": 1, "tickCount": 0, "tickSpacing": 22,
                                                               "graduated": 1, "limit": 74.5]), 347, 25)
        #expect(worst(render(s), want) <= 1)
    }

    @Test func aSquareBezelFieldIsTheSquareFieldPart() {
        _ = freshApp()
        let f = NSTextField(frame: NSRect(x: 0, y: 0, width: 80, height: 22))
        f.usesSquareBezel = true
        f.stringValue = "16"
        #expect(worst(render(f), renderPart("textfield.square", PartState(label: "16"), 80, 22)) <= 1)
    }

    @Test func aSeparatorBoxIsTheSeparatorPart() {
        _ = freshApp()
        let b = NSBox(frame: NSRect(x: 0, y: 0, width: 200, height: 5))
        b.boxType = .separator
        let want = renderPart("rule.separator", PartState(), 200, 5, rect: CGRect(x: 0, y: 2, width: 200, height: 1))
        #expect(worst(render(b), want) <= 1)
    }

    @Test func aTitledBoxDrawsTheGroupBox() {
        _ = freshApp()
        let b = NSBox(frame: NSRect(x: 0, y: 0, width: 200, height: 80))
        b.title = "Options"
        #expect(inked(render(b)))
    }

    @Test func aVerticalSliderDraws() {
        _ = freshApp()
        let s = NSSlider(frame: NSRect(x: 0, y: 0, width: 25, height: 120))
        #expect(s.isVertical && inked(render(s)))
    }

    /// The focused field's halo is Appearance's `focusring`, 3 px outside it.
    @Test func theFocusedFieldHasTheFocusRing() {
        let provider = freshApp()
        let f = NSTextField(frame: NSRect(x: 40, y: 60, width: 173, height: 22))
        let w = keyWindow([f])
        w.display()
        let before = provider.backends.last!.image!
        #expect(w.makeFirstResponder(f))
        w.display()
        let after = provider.backends.last!.image!
        // One px outside the field's left edge, in the middle: tinted only
        // when focused. Base y (bottom-left) 60..82 → image rows from the top.
        let row = Int(w.frame.height) - 71, col = 38
        #expect(pixel(before, col, row) != pixel(after, col, row))
    }
}

// MARK: - Behaviour

@MainActor @Suite(.serialized) struct ButtonBehaviourTests {
    @Test func aClickSendsTheActionToTheTarget() {
        _ = freshApp()
        let t = Target()
        let b = NSButton(frame: NSRect(x: 20, y: 20, width: 100, height: 23))
        b.target = t; b.action = Selector("go:")
        let w = keyWindow([b])
        click(NSPoint(x: 60, y: 30), in: w)
        #expect(t.log == ["go NSButton"])
        #expect(b.state == .off, "a push button keeps its state")
    }

    @Test func draggingOffBeforeReleaseCancels() {
        _ = freshApp()
        let t = Target()
        let b = NSButton(frame: NSRect(x: 20, y: 20, width: 100, height: 23))
        b.target = t; b.action = Selector("go:")
        let w = keyWindow([b])
        NSApp.sendEvent(mouse(.leftMouseDown, NSPoint(x: 60, y: 30), in: w))
        #expect(b.cell?.isHighlighted == true)
        NSApp.sendEvent(mouse(.leftMouseDragged, NSPoint(x: 250, y: 150), in: w))
        #expect(b.cell?.isHighlighted == false)
        NSApp.sendEvent(mouse(.leftMouseUp, NSPoint(x: 250, y: 150), in: w))
        #expect(t.log.isEmpty)
    }

    @Test func aDisabledButtonDoesNothing() {
        _ = freshApp()
        let t = Target()
        let b = NSButton(frame: NSRect(x: 20, y: 20, width: 100, height: 23))
        b.target = t; b.action = Selector("go:"); b.isEnabled = false
        let w = keyWindow([b])
        click(NSPoint(x: 60, y: 30), in: w)
        b.performClick(nil)
        #expect(t.log.isEmpty)
    }

    /// No target: the action goes up the responder chain, starting at the
    /// key window's first responder (a button takes no focus, so the view
    /// that has it keeps it and gets the action).
    @Test func aNilTargetUsesTheResponderChain() {
        _ = freshApp()
        let b = NSButton(frame: NSRect(x: 20, y: 20, width: 100, height: 23))
        b.action = Selector("probeAction:")
        let probe = Probe("content", NSRect(x: 200, y: 20, width: 20, height: 20), focusable: true)
        let w = keyWindow([b, probe])
        _ = w.makeFirstResponder(probe)
        click(NSPoint(x: 60, y: 30), in: w)
        #expect(probe.log.contains("action content"))
    }

    @Test func aCheckboxCyclesItsState() {
        _ = freshApp()
        let b = NSButton(frame: NSRect(x: 20, y: 20, width: 100, height: 18))
        b.setButtonType(.switch)
        let w = keyWindow([b])
        click(NSPoint(x: 25, y: 28), in: w)
        #expect(b.state == .on)
        click(NSPoint(x: 25, y: 28), in: w)
        #expect(b.state == .off)
        b.allowsMixedState = true
        b.performClick(nil); b.performClick(nil)
        #expect(b.state == .mixed)
        b.performClick(nil)
        #expect(b.state == .off)
    }

    @Test func radiosWithOneActionAreOneGroup() {
        _ = freshApp()
        let t = Target()
        let a = NSButton(radioButtonWithTitle: "Blue", target: t, action: Selector("go:"))
        let g = NSButton(radioButtonWithTitle: "Graphite", target: t, action: Selector("go:"))
        a.setFrameOrigin(NSPoint(x: 20, y: 60)); g.setFrameOrigin(NSPoint(x: 20, y: 30))
        _ = keyWindow([a, g])
        a.performClick(nil)
        #expect(a.state == .on && g.state == .off)
        g.performClick(nil)
        #expect(a.state == .off && g.state == .on)
        g.performClick(nil)
        #expect(g.state == .on, "a radio stays on when clicked again")
    }

    @Test func returnPressesTheDefaultButtonAndEscapeTheCancelButton() {
        _ = freshApp()
        let t = Target()
        let ok = NSButton(title: "OK", target: t, action: Selector("go:"))
        ok.keyEquivalent = "\r"
        let cancel = NSButton(title: "Cancel", target: t, action: Selector("slid:"))
        cancel.keyEquivalent = "\u{1b}"
        cancel.setFrameOrigin(NSPoint(x: 120, y: 0))
        let w = keyWindow([ok, cancel])
        NSApp.sendEvent(key("\r", in: w))
        #expect(t.log == ["go NSButton"])
        NSApp.sendEvent(key("\u{1b}", in: w))
        #expect(t.log.count == 2 && t.log[1].hasPrefix("slid"))
    }

    @Test func aKeyEquivalentWithCommandNeedsCommand() {
        _ = freshApp()
        let t = Target()
        let b = NSButton(title: "Save", target: t, action: Selector("go:"))
        b.keyEquivalent = "s"
        b.keyEquivalentModifierMask = .command
        let w = keyWindow([b])
        NSApp.sendEvent(key("s", in: w))
        #expect(t.log.isEmpty)
        NSApp.sendEvent(key("s", .command, in: w))
        #expect(t.log == ["go NSButton"])
    }
}

@MainActor @Suite(.serialized) struct TextFieldBehaviourTests {
    @MainActor final class Watcher: NSTextFieldDelegate {
        var log: [String] = []
        func controlTextDidBeginEditing(_ obj: Notification) { log.append("begin") }
        func controlTextDidChange(_ obj: Notification) { log.append("change") }
        func controlTextDidEndEditing(_ obj: Notification) {
            log.append("end \(obj.userInfo?["NSTextMovement"] as? Int ?? -1)")
        }
    }

    func type(_ s: String, in w: NSWindow) { for ch in s { NSApp.sendEvent(key(String(ch), in: w)) } }

    @Test func typingReplacesTheSelectionAndNotifies() {
        _ = freshApp()
        let f = NSTextField(frame: NSRect(x: 20, y: 100, width: 120, height: 22))
        f.stringValue = "old"
        let watcher = Watcher()
        f.delegate = watcher
        let w = keyWindow([f])
        #expect(w.makeFirstResponder(f))
        #expect(f.currentEditor() != nil)
        type("12", in: w)
        #expect(f.stringValue == "12")
        NSApp.sendEvent(key("\u{7f}", in: w))
        #expect(f.stringValue == "1")
        #expect(watcher.log == ["begin", "change", "change", "change"])
        _ = w.makeFirstResponder(nil)
        #expect(watcher.log.last == "end \(NSTextMovement.other.rawValue)")
        #expect(f.stringValue == "1" && f.currentEditor() == nil)
    }

    @Test func tabEndsEditingAndMovesToTheNextField() {
        _ = freshApp()
        let a = NSTextField(frame: NSRect(x: 20, y: 140, width: 120, height: 22))
        let b = NSTextField(frame: NSRect(x: 20, y: 100, width: 120, height: 22))
        let watcher = Watcher()
        a.delegate = watcher
        let w = keyWindow([a, b])
        _ = w.makeFirstResponder(a)
        type("x", in: w)
        NSApp.sendEvent(key("\t", in: w))
        #expect(w.firstResponder === b)
        #expect(watcher.log.last == "end \(NSTextMovement.tab.rawValue)")
        NSApp.sendEvent(key("\t", .shift, in: w))
        #expect(w.firstResponder === a)
    }

    @Test func returnSendsTheFieldsActionElseTheDefaultButton() {
        _ = freshApp()
        let t = Target()
        let f = NSTextField(frame: NSRect(x: 20, y: 100, width: 120, height: 22))
        let ok = NSButton(title: "Convert", target: t, action: Selector("slid:"))
        ok.keyEquivalent = "\r"
        let w = keyWindow([f, ok])
        _ = w.makeFirstResponder(f)
        type("2.5", in: w)
        NSApp.sendEvent(key("\r", in: w))
        #expect(t.log == ["slid 0.0"], "the default button, which reads its own value")
        #expect(f.doubleValue == 2.5)
        f.target = t; f.action = Selector("go:")
        NSApp.sendEvent(key("\r", in: w))
        #expect(t.log.last == "go NSTextField")
        #expect(w.firstResponder === f, "the field stays first responder")
    }

    @Test func arrowsMoveAndShiftArrowsSelect() {
        _ = freshApp()
        let f = NSTextField(frame: NSRect(x: 20, y: 100, width: 120, height: 22))
        f.stringValue = "abc"
        let w = keyWindow([f])
        _ = w.makeFirstResponder(f)
        NSApp.sendEvent(key("\u{f703}", in: w))           // → collapses to the end
        NSApp.sendEvent(key("\u{f702}", .shift, in: w))   // ⇧← selects "c"
        #expect(f.editor.map { ($0.string as NSString).substring(with: $0.selectedRange) } == "c")
        type("Z", in: w)
        #expect(f.stringValue == "abZ")
        NSApp.sendEvent(key("a", .command, in: w))
        #expect(f.editor.map { ($0.string as NSString).substring(with: $0.selectedRange) } == "abZ")
    }

    @Test func copyAndPasteWorkWithinTheApp() {
        _ = freshApp()
        let a = NSTextField(frame: NSRect(x: 20, y: 140, width: 120, height: 22))
        a.stringValue = "42"
        let b = NSTextField(frame: NSRect(x: 20, y: 100, width: 120, height: 22))
        let w = keyWindow([a, b])
        _ = w.makeFirstResponder(a)
        #expect(NSApp.sendAction(Selector("copy:"), to: nil, from: nil))
        _ = w.makeFirstResponder(b)
        #expect(NSApp.sendAction(Selector("paste:"), to: nil, from: nil))
        #expect(b.stringValue == "42")
    }

    @Test func aClickPlacesTheCaret() {
        _ = freshApp()
        let f = NSTextField(frame: NSRect(x: 20, y: 100, width: 120, height: 22))
        f.stringValue = "hello"
        let w = keyWindow([f])
        // A click near the field's left edge: the field becomes first
        // responder and the caret goes before the first character.
        click(NSPoint(x: 24, y: 110), in: w)
        #expect(w.firstResponder === f)
        #expect(f.editor?.selectedRange == NSRange(location: 0, length: 0))
    }

    /// The caret blinks on a repeating timer at Jaguar's rate; each tick
    /// toggles it. No waiting: the timer is checked, then ticked by hand.
    @Test func theCaretBlinks() {
        _ = freshApp()
        let f = NSTextField(frame: NSRect(x: 20, y: 100, width: 120, height: 22))
        let w = keyWindow([f])
        _ = w.makeFirstResponder(f)
        let e = try! #require(f.editor)
        #expect(e.isBlinking && e.caretVisible)
        e.blink()
        #expect(!e.caretVisible)
        e.blink()
        #expect(e.caretVisible)
        _ = w.makeFirstResponder(nil)
        #expect(!e.isBlinking)
    }

    @Test func aLabelIsNotEditable() {
        _ = freshApp()
        let l = NSTextField(labelWithString: "Amount:")
        #expect(!l.isEditable && !l.isBezeled && !l.acceptsFirstResponder)
        #expect(l.frame.height == 17 && l.frame.width > 30)
    }

    @Test func aSecureFieldShowsBullets() {
        _ = freshApp()
        let s = NSSecureTextField(frame: NSRect(x: 0, y: 0, width: 100, height: 22))
        s.stringValue = "pw"
        #expect((s.cell as? NSTextFieldCell)?.displayText(s.stringValue) == "\u{2022}\u{2022}")
    }
}

@MainActor @Suite(.serialized) struct SliderAndValueTests {
    @Test func aClickMovesTheKnobAndSendsTheAction() {
        _ = freshApp()
        let t = Target()
        let s = NSSlider(value: 0, minValue: 0, maxValue: 100, target: t, action: Selector("slid:"))
        s.frame = NSRect(x: 20, y: 20, width: 217, height: 21)
        let w = keyWindow([s])
        // Knob centre travels from 8.5 to w-8.5: the middle is 50.
        click(NSPoint(x: 20 + 108.5, y: 30), in: w)
        #expect(abs(s.doubleValue - 50) < 0.5)
        #expect(t.log.first?.hasPrefix("slid 50") == true)
    }

    @Test func tickMarkValuesOnlySnaps() {
        _ = freshApp()
        let s = NSSlider(frame: NSRect(x: 0, y: 0, width: 100, height: 25))
        s.minValue = 0; s.maxValue = 10; s.numberOfTickMarks = 3
        s.allowsTickMarkValuesOnly = true
        s.doubleValue = 6.9
        #expect(s.doubleValue == 5)
        #expect(s.tickMarkValue(at: 2) == 10)
        s.doubleValue = 42
        #expect(s.doubleValue == 10)
    }

    @Test func valuesConvertAsCocoasDo() {
        _ = freshApp()
        let f = NSTextField(frame: .zero)
        f.stringValue = " 3.5 kg"
        #expect(f.doubleValue == 3.5 && f.integerValue == 3)
        f.doubleValue = 2
        #expect(f.stringValue == "2")
        f.doubleValue = 1.25
        #expect(f.stringValue == "1.25")
        let b = NSButton(checkboxWithTitle: "x", target: nil, action: nil)
        b.integerValue = 1
        #expect(b.state == .on)
    }

    @Test func fontsAreJaguarsSizes() {
        #expect(NSFont.systemFontSize == 13 && NSFont.smallSystemFontSize == 11 && NSFont.labelFontSize == 10)
        let f = NSFont.systemFont(ofSize: 0)
        #expect(f.pointSize == 13 && f.ascender > 8 && f.descender < 0)
        #expect(NSFont(name: "Monaco", size: 10) != nil)
    }
}
