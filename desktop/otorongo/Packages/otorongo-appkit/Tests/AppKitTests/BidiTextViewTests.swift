// SPDX-License-Identifier: BSD-2-Clause
//
// NSTextView and bidirectional text (PHASE6 S5): the writing-direction
// actions and their validation, and the keys that move by the screen on a
// line with right-to-left text (Option-arrows, Command-arrows, a selection
// collapsed by Left or Right).

import Testing
@testable @_spi(Otorongo) import AppKit

private let left = "\u{f702}", right = "\u{f703}"
private let alef = "\u{05D0}", bet = "\u{05D1}", gimel = "\u{05D2}"

@MainActor
private func make(_ text: String) -> (NSWindow, NSTextView) {
    _ = freshApp()
    let size = NSSize(width: 400, height: 120)
    let w = window(size)
    let tv = NSTextView(frame: NSRect(origin: .zero, size: size))
    tv.allowsUndo = true
    tv.string = text
    w.contentView?.addSubview(tv)
    w.makeKeyAndOrderFront(nil)
    _ = w.makeFirstResponder(tv)
    return (w, tv)
}

@MainActor private func press(_ chars: String, _ flags: NSEvent.ModifierFlags = [], _ w: NSWindow) {
    NSApp.sendEvent(key(chars, flags, in: w))
}

@MainActor private func base(_ tv: NSTextView, at i: Int) -> NSWritingDirection {
    ((unsafe tv.textStorage?.attribute(.paragraphStyle, at: i, effectiveRange: nil)) as? NSParagraphStyle)?.baseWritingDirection ?? .natural
}

@MainActor @Suite(.serialized) struct BidiTextViewTests {
    @Test func baseWritingDirectionActsOnTheSelectedParagraphsOnly() {
        let (_, tv) = make("one\ntwo\nthree")
        tv.selectedRange = NSRange(location: 5, length: 0)     // in "two"
        #expect(NSApp.sendAction(Selector("makeBaseWritingDirectionRightToLeft:"), to: nil, from: nil), "reaches the view by the responder chain")
        #expect(base(tv, at: 0) == .natural && base(tv, at: 5) == .rightToLeft && base(tv, at: 10) == .natural)
        tv.selectedRange = NSRange(location: 0, length: 13)
        tv.makeBaseWritingDirectionLeftToRight(nil)
        #expect([0, 5, 10].allSatisfy { base(tv, at: $0) == .leftToRight })
        tv.makeBaseWritingDirectionNatural(nil)
        #expect([0, 5, 10].allSatisfy { base(tv, at: $0) == .natural })
        #expect(tv.string == "one\ntwo\nthree")
    }

    @Test func aBaseDirectionChangeRelaysTheParagraph() {
        let (_, tv) = make("abc")
        let lm = tv.layoutManager!
        let before = lm.insertionPoint(forCharacterIndex: 0).x
        tv.selectedRange = NSRange(location: 1, length: 0)
        tv.makeBaseWritingDirectionRightToLeft(nil)
        let after = lm.insertionPoint(forCharacterIndex: 0).x
        #expect(after > before + 50, "the text now starts at the right edge: \(before) -> \(after)")
        // Undo puts the paragraph back.
        tv.undoManager?.undo()
        #expect(base(tv, at: 0) == .natural)
    }

    @Test func textWritingDirectionMarksTheSelectionAndNaturalClearsIt() {
        let (_, tv) = make("xabcx")
        tv.selectedRange = NSRange(location: 1, length: 3)
        #expect(NSApp.sendAction(Selector("makeTextWritingDirectionRightToLeft:"), to: nil, from: nil))
        func dir(_ i: Int) -> Int? { unsafe tv.textStorage?.attribute(.writingDirection, at: i, effectiveRange: nil) as? Int }
        #expect(dir(0) == nil && dir(1) == 1 && dir(3) == 1 && dir(4) == nil)
        tv.makeTextWritingDirectionLeftToRight(nil)
        #expect(dir(2) == 0)
        tv.makeTextWritingDirectionNatural(nil)
        #expect((0..<5).allSatisfy { dir($0) == nil })
        // (An embedding leaves Latin letters in their order; the layout tests cover what the attribute does to levels.)
    }

    @Test func theDirectionItemsValidateAndShowWhatTheSelectionHas() {
        let (_, tv) = make("one\ntwo")
        tv.isRichText = true
        func item(_ name: String) -> NSMenuItem { NSMenuItem(title: name, action: Selector(name), keyEquivalent: "") }
        let natural = item("makeBaseWritingDirectionNatural:"), rtl = item("makeBaseWritingDirectionRightToLeft:")
        #expect(tv.validateMenuItem(natural) && tv.validateMenuItem(rtl))
        #expect(natural.state == .on && rtl.state == .off)
        tv.selectedRange = NSRange(location: 4, length: 0)
        tv.makeBaseWritingDirectionRightToLeft(nil)
        _ = tv.validateMenuItem(natural); _ = tv.validateMenuItem(rtl)
        #expect(natural.state == .off && rtl.state == .on)
        // A selection across paragraphs that differ ticks none.
        tv.selectedRange = NSRange(location: 0, length: 7)
        _ = tv.validateMenuItem(natural); _ = tv.validateMenuItem(rtl)
        #expect(natural.state == .off && rtl.state == .off)
        let text = item("makeTextWritingDirectionLeftToRight:"), none = item("makeTextWritingDirectionNatural:")
        #expect(tv.validateMenuItem(text) && tv.validateMenuItem(none))
        #expect(none.state == .on && text.state == .off)
        tv.makeTextWritingDirectionLeftToRight(nil)
        _ = tv.validateMenuItem(text); _ = tv.validateMenuItem(none)
        #expect(text.state == .on && none.state == .off)
        tv.isEditable = false
        #expect(!tv.validateMenuItem(rtl) && !tv.validateMenuItem(text))
        tv.isEditable = true
        tv.isRichText = false
        #expect(!tv.validateMenuItem(rtl), "plain text has no paragraph styles")
    }

    @Test func optionArrowsGoByTheWordsOnTheScreen() {
        let (w, tv) = make("ab \(alef)\(bet)\(gimel) cd")      // a0 b1 _2 א3 ב4 ג5 _6 c7 d8
        func x(_ i: Int) -> CGFloat { tv.layoutManager!.insertionPoint(forCharacterIndex: i).x }
        tv.selectedRange = NSRange(location: 0, length: 0)
        press(right, .option, w)
        #expect(tv.selectedRange.location == 2)
        press(right, .option, w)
        let over = tv.selectedRange.location
        #expect(abs(x(over) - [3, 4, 5, 6].map(x).max()!) < 0.5, "over the Hebrew word to its right edge, not to \(over)")
        press(right, .option, w)
        #expect(tv.selectedRange.location == 9, "then the last word")
        press(left, .option, w)
        #expect(tv.selectedRange.location == 7 || abs(x(tv.selectedRange.location) - x(7)) < 0.5)
        // With Shift the selection grows from where it started.
        tv.selectedRange = NSRange(location: 0, length: 0)
        press(right, [.option, .shift], w)
        #expect(tv.selectedRange == NSRange(location: 0, length: 2))
    }

    @Test func commandArrowsGoToTheScreensEndsOfARightToLeftLine() {
        let (w, tv) = make("ab \(alef)\(bet)")
        tv.selectedRange = NSRange(location: 1, length: 0)
        tv.makeBaseWritingDirectionRightToLeft(nil)          // on screen: בא ab, the text starts at the right
        tv.selectedRange = NSRange(location: 2, length: 0)
        press(left, .command, w)
        #expect(tv.selectedRange.location == 5, "the left end is the text's end here")
        press(right, .command, w)
        #expect(tv.selectedRange.location == 0)
        press(left, [.command, .shift], w)
        #expect(tv.selectedRange == NSRange(location: 0, length: 5))
        // Control-A and Control-E stay the text's own start and end.
        press("e", .control, w)
        #expect(tv.selectedRange.location == 5)
        press("a", .control, w)
        #expect(tv.selectedRange.location == 0)
    }

    @Test func leftAndRightCollapseASelectionToTheScreensEnd() {
        let (w, tv) = make("ab \(alef)\(bet)")
        tv.selectedRange = NSRange(location: 1, length: 0)
        tv.makeBaseWritingDirectionRightToLeft(nil)
        tv.selectedRange = NSRange(location: 0, length: 5)
        press(left, w)
        #expect(tv.selectedRange == NSRange(location: 5, length: 0), "Left goes to the left of the selection, the text's end")
        tv.selectedRange = NSRange(location: 0, length: 5)
        press(right, w)
        #expect(tv.selectedRange == NSRange(location: 0, length: 0))
        // A left-to-right line keeps the logical ends.
        let (w2, plain) = make("plain text")
        plain.selectedRange = NSRange(location: 2, length: 4)
        press(left, w2)
        #expect(plain.selectedRange == NSRange(location: 2, length: 0))
    }
}

@MainActor private func press(_ chars: String, _ w: NSWindow) { press(chars, [], w) }
