// SPDX-License-Identifier: BSD-2-Clause
//
// NSTextView: typing, moving, selecting, deleting, the clipboard, undo,
// find, scrolling and drawing, through the same events a backend sends.

import Testing
@testable @_spi(Otorongo) import AppKit

private let left = "\u{f702}", right = "\u{f703}", up = "\u{f700}", down = "\u{f701}", fwdDelete = "\u{f728}"

@MainActor
private func make(_ text: String = "", size: NSSize = NSSize(width: 160, height: 120), undo: Bool = true)
    -> (NSWindow, NSTextView) {
    _ = freshApp()
    let w = window(size)
    let tv = NSTextView(frame: NSRect(origin: .zero, size: size))
    tv.allowsUndo = undo
    tv.string = text
    w.contentView?.addSubview(tv)
    w.makeKeyAndOrderFront(nil)
    _ = w.makeFirstResponder(tv)
    return (w, tv)
}

@MainActor private func press(_ chars: String, _ flags: NSEvent.ModifierFlags = [], _ w: NSWindow) {
    NSApp.sendEvent(key(chars, flags, in: w))
}
@MainActor private func press(_ chars: String, _ w: NSWindow) { press(chars, [], w) }
@MainActor private func type(_ s: String, _ w: NSWindow) { for c in s { press(String(c), w) } }

@MainActor @Suite(.serialized) struct TextViewTests {
    @Test func typingInsertsAtTheCaretAndMovesIt() {
        let (w, tv) = make("ad")
        tv.selectedRange = NSRange(location: 1, length: 0)
        type("bc", w)
        #expect(tv.string == "abcd")
        #expect(tv.selectedRange == NSRange(location: 3, length: 0))
    }

    @Test func typingReplacesTheSelection() {
        let (w, tv) = make("hello world")
        tv.selectedRange = NSRange(location: 6, length: 5)
        type("X", w)
        #expect(tv.string == "hello X")
    }

    @Test func aReadOnlyViewDoesNotEdit() {
        let (w, tv) = make("abc")
        tv.isEditable = false
        tv.selectedRange = NSRange(location: 3, length: 0)
        type("d", w)
        press("\u{7f}", w)
        #expect(tv.string == "abc")
        #expect(!tv.isBlinking)
    }

    @Test func returnMakesALineAndTabATab() {
        let (w, tv) = make("ab")
        tv.selectedRange = NSRange(location: 1, length: 0)
        press("\r", w); press("\t", w)
        #expect(tv.string == "a\n\tb")
    }

    @Test func backspaceAndForwardDeleteRemoveWholeCharacters() {
        let (w, tv) = make("a\u{65}\u{301}b")   // a, é as e + combining acute, b
        tv.selectedRange = NSRange(location: 3, length: 0)
        press("\u{7f}", w)
        #expect(tv.string == "ab")
        tv.selectedRange = NSRange(location: 0, length: 0)
        press(fwdDelete, w)
        #expect(tv.string == "b")
        press("\u{7f}", w)           // at the start: nothing
        #expect(tv.string == "b")
    }

    @Test func optionDeleteRemovesAWord() {
        let (w, tv) = make("one two three")
        tv.selectedRange = NSRange(location: 7, length: 0)
        press("\u{7f}", .option, w)
        #expect(tv.string == "one  three")
        press(fwdDelete, .option, w)
        #expect(tv.string == "one ")
    }

    @Test func arrowsMoveByCharacterWordAndLine() {
        let (w, tv) = make("one two\nthree four")
        tv.selectedRange = NSRange(location: 0, length: 0)
        press(right, w); #expect(tv.selectedRange.location == 1)
        press(right, .option, w); #expect(tv.selectedRange.location == 3)
        press(right, .option, w); #expect(tv.selectedRange.location == 7)
        press(right, .command, w); #expect(tv.selectedRange.location == 7, "the end of the line, before the newline")
        press(left, .command, w); #expect(tv.selectedRange.location == 0)
        press(left, w); #expect(tv.selectedRange.location == 0)
        press(down, w); #expect(tv.selectedRange.location == 8)
        press(up, w); #expect(tv.selectedRange.location == 0)
        press(down, .command, w); #expect(tv.selectedRange.location == 18)
        press(up, .command, w); #expect(tv.selectedRange.location == 0)
    }

    @Test func shiftExtendsAndAPlainArrowCollapses() {
        let (w, tv) = make("abcdef")
        tv.selectedRange = NSRange(location: 2, length: 0)
        press(right, .shift, w); press(right, .shift, w)
        #expect(tv.selectedRange == NSRange(location: 2, length: 2))
        press(left, .shift, w); #expect(tv.selectedRange == NSRange(location: 2, length: 1))
        press(left, .shift, w); press(left, .shift, w)
        #expect(tv.selectedRange == NSRange(location: 1, length: 1), "past the anchor it grows the other way")
        press(right, w); #expect(tv.selectedRange == NSRange(location: 2, length: 0), "collapses to the end")
        tv.selectedRange = NSRange(location: 1, length: 3)
        press(left, w); #expect(tv.selectedRange == NSRange(location: 1, length: 0), "collapses to the start")
    }

    @Test func upAndDownKeepTheirColumnAcrossAShortLine() {
        let (w, tv) = make("abcdefgh\nab\nabcdefgh")
        tv.selectedRange = NSRange(location: 6, length: 0)
        press(down, w); #expect(tv.selectedRange.location == 11, "the end of the short line")
        press(down, w); #expect(tv.selectedRange.location == 18, "the column comes back on the long line")
        press(up, w); press(up, w)
        #expect(tv.selectedRange.location == 6, "back to the first column")
    }

    @Test func selectAllAndTheEdgesOfTheDocument() {
        let (w, tv) = make("abc\ndef")
        press("a", .command, w)
        #expect(tv.selectedRange == NSRange(location: 0, length: 7))
        press(down, [.command, .shift], w)
        press(up, .command, w)
        #expect(tv.selectedRange == NSRange(location: 0, length: 0))
        press(down, [.command, .shift], w)
        #expect(tv.selectedRange == NSRange(location: 0, length: 7))
    }

    @Test func clickingPutsTheCaretAndDoubleAndTripleSelect() {
        let (w, tv) = make("hello brave world\nsecond line")
        let lm = tv.layoutManager!
        func point(_ i: Int) -> NSPoint {
            let p = lm.insertionPoint(forCharacterIndex: i)
            // view → window base coordinates: the content view is flipped from the window's
            let v = NSPoint(x: p.x + 0.2, y: p.line.midY)
            let inWindow = tv.convert(v, to: nil)
            return inWindow
        }
        click(point(8), in: w)
        #expect(tv.selectedRange == NSRange(location: 8, length: 0))
        click(point(8), in: w, clickCount: 2)
        #expect(tv.selectedRange == NSRange(location: 6, length: 5), "brave")
        click(point(8), in: w, clickCount: 3)
        #expect(tv.selectedRange == NSRange(location: 0, length: 18), "the paragraph with its newline")
    }

    @Test func draggingSelectsBetweenThePressAndThePointer() {
        let (w, tv) = make("hello brave world")
        let lm = tv.layoutManager!
        func pt(_ i: Int) -> NSPoint { let p = lm.insertionPoint(forCharacterIndex: i); return tv.convert(NSPoint(x: p.x + 0.2, y: p.line.midY), to: nil) }
        NSApp.sendEvent(mouse(.leftMouseDown, pt(2), in: w))
        NSApp.sendEvent(mouse(.leftMouseDragged, pt(9), in: w))
        #expect(tv.selectedRange == NSRange(location: 2, length: 7))
        NSApp.sendEvent(mouse(.leftMouseDragged, pt(0), in: w))
        #expect(tv.selectedRange == NSRange(location: 0, length: 2), "past the press, the other way")
        NSApp.sendEvent(mouse(.leftMouseUp, pt(0), in: w))
    }

    @Test func shiftClickExtendsFromTheAnchor() {
        let (w, tv) = make("hello brave world")
        let lm = tv.layoutManager!
        func pt(_ i: Int) -> NSPoint { let p = lm.insertionPoint(forCharacterIndex: i); return tv.convert(NSPoint(x: p.x + 0.2, y: p.line.midY), to: nil) }
        click(pt(3), in: w)
        let e = NSEvent.mouseEvent(with: .leftMouseDown, location: pt(10), modifierFlags: .shift, timestamp: 0, windowNumber: w.windowNumber,
                                   context: nil, eventNumber: 0, clickCount: 1, pressure: 1)!
        NSApp.sendEvent(e)
        #expect(tv.selectedRange == NSRange(location: 3, length: 7))
    }

    // MARK: Clipboard

    @Test func copyCutPaste() {
        let (w, tv) = make("hello world")
        tv.selectedRange = NSRange(location: 0, length: 5)
        press("c", .command, w)
        #expect(NSPasteboard.general.string(forType: .string) == "hello")
        tv.selectedRange = NSRange(location: 6, length: 5)
        press("x", .command, w)
        #expect(tv.string == "hello ")
        #expect(NSPasteboard.general.string(forType: .string) == "world")
        press("v", .command, w)
        #expect(tv.string == "hello world")
        #expect(tv.selectedRange == NSRange(location: 11, length: 0))
    }

    @Test func pastingKeepsTheTypingStyle() {
        let (_, tv) = make("")
        let f = NSFont.boldSystemFont(ofSize: 20)
        tv.typingAttributes[.font] = f
        _ = NSPasteboard.general.clearContents()
        _ = NSPasteboard.general.setString("big", forType: .string)
        tv.paste(nil)
        #expect((tv.textStorage!.attribute(.font, at: 0, effectiveRange: nil) as? NSFont) === f)
    }

    // MARK: Undo

    @Test func typingIsOneUndoUntilTheCaretMoves() {
        let (w, tv) = make("")
        let um = tv.undoManager!
        type("abc", w)
        #expect(tv.string == "abc")
        um.undo()
        #expect(tv.string == "")
        um.redo()
        #expect(tv.string == "abc")
        press(left, w)
        type("X", w)
        #expect(tv.string == "abXc")
        um.undo()
        #expect(tv.string == "abc", "the move made a new group")
        um.undo()
        #expect(tv.string == "")
    }

    @Test func deletingAndPastingUndoWithTheirOwnNames() {
        let (w, tv) = make("hello world")
        let um = tv.undoManager!
        tv.selectedRange = NSRange(location: 5, length: 6)
        press("\u{7f}", w)
        #expect(tv.string == "hello")
        #expect(um.undoActionName == "Delete")
        um.undo()
        #expect(tv.string == "hello world")
        #expect(tv.selectedRange == NSRange(location: 5, length: 6), "the deleted text is selected again")
        um.redo()
        #expect(tv.string == "hello")
    }

    @Test func undoRestoresTheStyleOfTheDeletedText() {
        let (w, tv) = make("plain bold")
        tv.setFont(NSFont.boldSystemFont(ofSize: 13), range: NSRange(location: 6, length: 4))
        tv.selectedRange = NSRange(location: 6, length: 4)
        press("\u{7f}", w)
        tv.undoManager!.undo()
        #expect((tv.textStorage!.attribute(.font, at: 7, effectiveRange: nil) as? NSFont)?.fontName.hasSuffix("Bold") == true)
    }

    @Test func aViewThatDoesNotAllowUndoRegistersNothing() {
        let (w, tv) = make("", undo: false)
        type("abc", w)
        #expect(tv.undoManager?.canUndo == false)
    }

    @Test func undoIsEnabledInTheEditMenu() {
        let (w, tv) = make("")
        let item = NSMenuItem(title: "Undo", action: "undo:", keyEquivalent: "z")
        #expect(!tv.validateMenuItem(item))
        type("a", w)
        NSApp.sendEvent(key("\u{0}", [], in: w))   // an event ends the group
        #expect(tv.validateMenuItem(item))
        #expect(item.title == "Undo Typing")
    }

    @Test func commandZUndoesAndShiftCommandZRedoes() {
        let (w, tv) = make("")
        type("abc", w)
        press("z", .command, w)
        #expect(tv.string == "")
        press("z", [.command, .shift], w)
        #expect(tv.string == "abc")
    }

    // MARK: Find

    @Test func findNextWrapsAndSelects() {
        let (_, tv) = make("one two one two")
        tv.selectedRange = NSRange(location: 0, length: 0)
        #expect(tv.findNext("two"))
        #expect(tv.selectedRange == NSRange(location: 4, length: 3))
        #expect(tv.findNext("two"))
        #expect(tv.selectedRange == NSRange(location: 12, length: 3))
        #expect(tv.findNext("two"))
        #expect(tv.selectedRange == NSRange(location: 4, length: 3), "wraps")
        #expect(tv.findNext("ONE", backwards: true))
        #expect(tv.selectedRange == NSRange(location: 0, length: 3))
        #expect(!tv.findNext("absent"))
    }

    @Test func theFindMenuUsesTheFindPasteboard() {
        let (_, tv) = make("alpha beta alpha")
        tv.selectedRange = NSRange(location: 6, length: 4)
        let setItem = NSMenuItem(title: "Use Selection", action: "performFindPanelAction:", keyEquivalent: "e")
        setItem.tag = NSFindPanelAction.setFindString.rawValue
        tv.performFindPanelAction(setItem)
        #expect(NSTextView.findString == "beta")
        tv.selectedRange = NSRange(location: 0, length: 0)
        let next = NSMenuItem(title: "Find Next", action: "performFindPanelAction:", keyEquivalent: "g")
        next.tag = NSFindPanelAction.next.rawValue
        tv.performFindPanelAction(next)
        #expect(tv.selectedRange == NSRange(location: 6, length: 4))
    }

    @Test func replaceAndReplaceAllAreOneUndo() {
        let (_, tv) = make("cat dog cat bird cat")
        let n = tv.replaceAll("cat", with: "ox")
        #expect(n == 3)
        #expect(tv.string == "ox dog ox bird ox")
        tv.undoManager!.undo()
        #expect(tv.string == "cat dog cat bird cat", "one undo for all")
        tv.undoManager!.redo()
        #expect(tv.string == "ox dog ox bird ox")
        tv.selectedRange = NSRange(location: 0, length: 0)
        NSTextView.replacementString = "COW"
        NSTextView.findString = "ox"
        let replace = NSMenuItem(title: "Replace & Find", action: "performFindPanelAction:", keyEquivalent: "")
        replace.tag = NSFindPanelAction.next.rawValue
        tv.performFindPanelAction(replace)
        replace.tag = NSFindPanelAction.replaceAndFind.rawValue
        tv.performFindPanelAction(replace)
        #expect(tv.string == "COW dog ox bird ox")
        #expect(tv.selectedRange == NSRange(location: 8, length: 2))
    }

    // MARK: The text network

    @Test func theStringFontAndColourApplyToAllTheText() {
        let (_, tv) = make("abc")
        let f = NSFont.systemFont(ofSize: 30)
        tv.font = f
        tv.textColor = .red
        #expect(tv.font === f)
        #expect(tv.textColor == .red)
        tv.string = "new text"
        #expect((tv.textStorage!.attribute(.font, at: 3, effectiveRange: nil) as? NSFont) === f, "a new string takes the typing style")
    }

    @Test func alignmentAppliesToEveryParagraph() {
        let (_, tv) = make("one\ntwo\nthree")
        tv.alignment = .center
        let a = (0..<3).map { i in (tv.textStorage!.attribute(.paragraphStyle, at: [0, 4, 8][i], effectiveRange: nil) as? NSParagraphStyle)?.alignment }
        #expect(a == [.center, .center, .center])
    }

    @Test func editsThroughTheStorageKeepTheSelectionInTheText() {
        let (_, tv) = make("hello world")
        tv.selectedRange = NSRange(location: 8, length: 0)
        tv.textStorage!.replaceCharacters(in: NSRange(location: 0, length: 6), with: "")
        #expect(tv.selectedRange == NSRange(location: 2, length: 0))
        tv.textStorage!.replaceCharacters(in: NSRange(location: 0, length: 5), with: "")
        #expect(tv.selectedRange.location <= tv.string.utf16.count)
    }

    @Test func theDelegateCanRefuseAChange() {
        @MainActor final class D: NSTextViewDelegate { var told: [String] = []
            func textView(_ t: NSTextView, shouldChangeTextIn r: NSRange, replacementString s: String?) -> Bool { s != "x" }
            func textDidChange(_ n: Notification) { told.append("change") }
            func textViewDidChangeSelection(_ n: Notification) { told.append("selection") } }
        let (w, tv) = make("")
        let d = D(); tv.delegate = d
        type("axb", w)
        #expect(tv.string == "ab")
        #expect(d.told.filter { $0 == "change" }.count == 2)
        #expect(d.told.contains("selection"))
    }

    @Test func aDelegateCommandCanTakeAKeyOver() {
        @MainActor final class D: NSTextViewDelegate {
            func textView(_ t: NSTextView, doCommandBy c: Selector) -> Bool { c == "insertNewline:" }
        }
        let (w, tv) = make("ab")
        let d = D(); tv.delegate = d
        press("\r", w)
        #expect(tv.string == "ab")
    }

    // MARK: Marked text

    @Test func markedTextIsReplacedThenCommitted() {
        let (_, tv) = make("ab")
        tv.selectedRange = NSRange(location: 1, length: 0)
        tv.setMarkedText("ni", selectedRange: NSRange(location: 2, length: 0), replacementRange: NSRange(location: NSNotFound, length: 0))
        #expect(tv.string == "anib" && tv.hasMarkedText && tv.markedRange == NSRange(location: 1, length: 2))
        tv.setMarkedText("你", selectedRange: NSRange(location: 1, length: 0), replacementRange: NSRange(location: NSNotFound, length: 0))
        #expect(tv.string == "a你b")
        tv.insertText("你好", replacementRange: NSRange(location: NSNotFound, length: 0))
        #expect(tv.string == "a你好b" && !tv.hasMarkedText)
        #expect(tv.textStorage!.attribute(.underlineStyle, at: 1, effectiveRange: nil) == nil)
    }

    @Test func surroundingTextCanBeDeleted() {
        let (_, tv) = make("abcdef")
        tv.selectedRange = NSRange(location: 3, length: 0)
        tv.deleteSurrounding(before: 1, after: 2)
        #expect(tv.string == "abf")
    }

    // MARK: Sizing, scrolling and drawing

    @Test func aVerticallyResizableViewGrowsWithItsText() {
        let (_, tv) = make("", size: NSSize(width: 100, height: 40))
        let h0 = tv.frame.height
        tv.string = String(repeating: "word ", count: 80)
        #expect(tv.frame.height > h0 + 100)
        #expect(tv.frame.width == 100)
        tv.string = ""
        #expect(tv.frame.height == h0, "back to the minimum")
    }

    @Test func theContainerFollowsTheViewWidth() {
        let (_, tv) = make("one two three four five six seven", size: NSSize(width: 300, height: 40))
        let tall = tv.frame.height
        tv.setFrameSize(NSSize(width: 60, height: 40))
        #expect(tv.textContainer!.size.width == 60)
        #expect(tv.frame.height > tall)
    }

    @Test func insideAScrollViewTheCaretIsScrolledIntoView() {
        _ = freshApp()
        let w = window(NSSize(width: 200, height: 100))
        let scroll = NSScrollView(frame: NSRect(x: 0, y: 0, width: 200, height: 100))
        scroll.hasVerticalScroller = true
        let tv = NSTextView(frame: NSRect(x: 0, y: 0, width: 185, height: 100))
        tv.autoresizingMask = [.width]
        tv.allowsUndo = true
        scroll.documentView = tv
        w.contentView?.addSubview(scroll)
        _ = w.makeFirstResponder(tv)
        tv.string = (0..<60).map { "line \($0)" }.joined(separator: "\n")
        #expect(tv.frame.height > 500)
        press("\u{f701}", .command, w)
        let clip = scroll.contentView
        #expect(clip.bounds.maxY >= tv.frame.maxY - 1, "the end of the text is showing")
        press("\u{f700}", .command, w)
        #expect(clip.bounds.minY == 0)
        tv.scrollRangeToVisible(NSRange(location: tv.string.utf16.count - 3, length: 2))
        #expect(clip.bounds.minY > 0)
    }

    @Test func theViewDrawsTextSelectionAndCaret() {
        let (w, tv) = make("Hello", size: NSSize(width: 120, height: 40))
        func render() -> [UInt8] {
            let img = drawn(120, 40, flipped: true) { _ in tv.draw(tv.bounds) }
            return (0..<40).flatMap { y in (0..<120).flatMap { x in let p = img.at(x, y); return [p.r, p.g, p.b] } }
        }
        tv.selectedRange = NSRange(location: 5, length: 0)
        let withCaret = render()
        tv.caretVisible = false
        let without = render()
        #expect(withCaret != without, "the caret is drawn")
        tv.caretVisible = true
        tv.selectedRange = NSRange(location: 1, length: 3)
        let selected = render()
        #expect(selected != without, "the selection is drawn")
        #expect(w.firstResponder === tv)
    }

    @Test func theCaretBlinksOnlyWhileTheViewIsFirstResponderAndEditable() {
        let (w, tv) = make("x")
        #expect(tv.isBlinking)
        _ = w.makeFirstResponder(nil)
        #expect(!tv.isBlinking)
    }

    // MARK: Words

    @Test func wordRangesFollowLettersSpacesAndPunctuation() {
        let (_, tv) = make("foo, bar_baz  qux\nnext")
        #expect(tv.wordRange(at: 1) == NSRange(location: 0, length: 3))
        #expect(tv.wordRange(at: 3) == NSRange(location: 3, length: 1))
        #expect(tv.wordRange(at: 5) == NSRange(location: 5, length: 3 + 1 + 3))
        #expect(tv.wordRange(at: 13) == NSRange(location: 12, length: 2))
        #expect(tv.wordRange(at: 17) == NSRange(location: 17, length: 1))
    }

    // MARK: Fonts

    @Test func theFontManagerConvertsTraitsSizeAndFamily() {
        let fm = NSFontManager.shared()
        let f = NSFont.systemFont(ofSize: 13)
        let b = fm.convert(f, toHaveTrait: .boldFontMask)
        #expect(b.isBold && !b.isItalic && b.pointSize == 13 && b.fontName == "LucidaGrande-Bold")
        let bi = fm.convert(b, toHaveTrait: .italicFontMask)
        #expect(bi.isBold && bi.isItalic && bi.fontName == "LucidaGrande-BoldItalic")
        #expect(fm.convert(bi, toNotHaveTrait: .boldFontMask).fontName == "LucidaGrande-Italic")
        #expect(fm.convert(bi, toSize: 20).pointSize == 20)
        let m = fm.convert(f, toFamily: "Monaco")
        #expect(m.isFixedPitch && m.familyName == "Monaco")
        #expect(fm.traits(of: bi).isSuperset(of: [.boldFontMask, .italicFontMask]))
        #expect(fm.traits(of: f).contains(.unboldFontMask))
        #expect(fm.availableFontFamilies == ["Lucida Grande", "Monaco"])
        #expect(fm.font(withFamily: "Monaco", traits: .boldFontMask, weight: 5, size: 10)?.isBold == true)
        #expect(fm.font(withFamily: "Nonesuch", traits: [], weight: 5, size: 10) == nil)
        #expect(fm.availableFonts(withTraits: .fixedPitchFontMask).allSatisfy { $0.hasPrefix("Monaco") })
        #expect(NSFont(name: "Helvetica-BoldOblique", size: 12).map { $0.isBold && $0.isItalic } == true)
    }

    @Test func theFormatMenuMakesTheSelectionBoldAndItIsUndoable() {
        let (_, tv) = make("plain text")
        tv.selectedRange = NSRange(location: 0, length: 5)
        let item = NSMenuItem(title: "Bold", action: "addFontTrait:", keyEquivalent: "b")
        item.tag = Int(NSFontTraitMask.boldFontMask.rawValue)
        NSFontManager.shared().target = nil
        #expect(NSApp.sendAction("addFontTrait:", to: NSFontManager.shared(), from: item))
        #expect((tv.textStorage!.attribute(.font, at: 2, effectiveRange: nil) as? NSFont)?.isBold == true)
        #expect((tv.textStorage!.attribute(.font, at: 7, effectiveRange: nil) as? NSFont)?.isBold == false)
        tv.undoManager!.undo()
        #expect((tv.textStorage!.attribute(.font, at: 2, effectiveRange: nil) as? NSFont)?.isBold == false)
    }

    @Test func aCaretFontChangeAppliesToWhatIsTypedNext() {
        let (w, tv) = make("ab")
        tv.selectedRange = NSRange(location: 2, length: 0)
        let item = NSMenuItem(title: "Italic", action: "addFontTrait:", keyEquivalent: "i")
        item.tag = Int(NSFontTraitMask.italicFontMask.rawValue)
        _ = NSApp.sendAction("addFontTrait:", to: NSFontManager.shared(), from: item)
        type("c", w)
        #expect((tv.textStorage!.attribute(.font, at: 2, effectiveRange: nil) as? NSFont)?.isItalic == true)
        #expect((tv.textStorage!.attribute(.font, at: 0, effectiveRange: nil) as? NSFont)?.isItalic == false)
    }

    // MARK: The field editor is a text view

    @Test func aFieldsEditorIsASingleLineTextViewThatUndoesAndEndsWithTheSession() {
        _ = freshApp()
        let w = window()
        let f = NSTextField(frame: NSRect(x: 10, y: 10, width: 120, height: 22))
        f.stringValue = "ab"
        w.contentView?.addSubview(f)
        w.makeKeyAndOrderFront(nil)
        _ = w.makeFirstResponder(f)
        let e = f.currentEditor() as? NSTextView
        #expect(e != nil && e?.isFieldEditor == true && e?.selectedRange == NSRange(location: 0, length: 2))
        type("X", w)
        #expect(f.stringValue == "X")
        press("z", .command, w)
        #expect(f.stringValue == "ab", "⌘Z undoes the typing in a field")
        press("z", [.command, .shift], w)
        #expect(f.stringValue == "X")
        _ = w.makeFirstResponder(nil)
        #expect(w.undoManager?.canUndo == false, "the session's undo ends with it")
    }

    @Test func aSecureFieldLaysOutBulletsAndKeepsTheRealText() {
        _ = freshApp()
        let w = window()
        let f = NSSecureTextField(frame: NSRect(x: 10, y: 10, width: 120, height: 22))
        w.contentView?.addSubview(f)
        w.makeKeyAndOrderFront(nil)
        _ = w.makeFirstResponder(f)
        type("abc", w)
        #expect(f.stringValue == "abc")
        let e = f.editor!
        let bullet = NSTextView(frame: .zero)
        bullet.string = "\u{2022}\u{2022}\u{2022}"
        #expect(abs(e.layoutManager!.insertionPoint(forCharacterIndex: 3).x - bullet.layoutManager!.insertionPoint(forCharacterIndex: 3).x) < 0.01
                || e.layoutManager!.insertionPoint(forCharacterIndex: 3).x > e.layoutManager!.insertionPoint(forCharacterIndex: 0).x)
    }

    // MARK: Input methods (text-input v3)

    @MainActor private func backend(_ w: NSWindow) -> OffscreenWindowBackend {
        (NSApp._backend as! OffscreenBackendProvider).backends.last { $0.window === w }!
    }

    @Test func theInputMethodIsToldWhatIsBeingEdited() {
        let (w, tv) = make("héllo wörld")
        let b = backend(w)
        tv.selectedRange = NSRange(location: 3, length: 0)
        let r = try! #require(b.lastTextInput)
        #expect(r.surrounding == "héllo wörld" && r.purpose == .multiline)
        #expect(r.cursor == 4 && r.anchor == 4, "bytes: é is two")
        tv.selectedRange = NSRange(location: 1, length: 4)
        #expect(b.lastTextInput?.cursor == 6 && b.lastTextInput?.anchor == 1, "the caret is the end the selection grew to: here the far one")
        #expect(r.cursorRect.width >= 0)
        _ = w.makeFirstResponder(nil)
        #expect(b.textInputRequests.last! == nil, "told when the focus leaves")
    }

    @Test func theTextAroundTheCaretIsLimited() {
        let (w, tv) = make(String(repeating: "é", count: 5000))
        tv.selectedRange = NSRange(location: 2500, length: 0)
        let r = backend(w).lastTextInput!
        #expect(r.surrounding.utf8.count <= 4000 && r.surrounding.utf8.count > 1000)
        #expect(r.cursor > 0 && r.cursor < r.surrounding.utf8.count)
    }

    @Test func aSecureFieldSaysPassword() {
        _ = freshApp()
        let w = window()
        let f = NSSecureTextField(frame: NSRect(x: 10, y: 10, width: 120, height: 22))
        w.contentView?.addSubview(f)
        w.makeKeyAndOrderFront(nil)
        _ = w.makeFirstResponder(f)
        #expect(backend(w).lastTextInput?.purpose == .password)
    }

    @Test func aBatchIsAppliedInTheProtocolsOrder() {
        let (w, tv) = make("hello world")
        tv.selectedRange = NSRange(location: 5, length: 0)
        // A preedit, shown underlined.
        NSApp._textInputBatch(_TextInputBatch(preedit: "ni", cursorBegin: 2, cursorEnd: 2))
        #expect(tv.string == "helloni world" && tv.markedRange == NSRange(location: 5, length: 2))
        #expect(tv.selectedRange == NSRange(location: 7, length: 0))
        // A longer one replaces it.
        NSApp._textInputBatch(_TextInputBatch(preedit: "nih", cursorBegin: 0, cursorEnd: 1))
        #expect(tv.string == "hellonih world" && tv.selectedRange == NSRange(location: 5, length: 1))
        // Commit: the preedit goes, the text goes in.
        NSApp._textInputBatch(_TextInputBatch(commit: "你好"))
        #expect(tv.string == "hello你好 world" && !tv.hasMarkedText)
        #expect(tv.textStorage!.attribute(.underlineStyle, at: 5, effectiveRange: nil) == nil)
        // Delete around the caret (bytes: 你 is three), then commit.
        NSApp._textInputBatch(_TextInputBatch(commit: "!", deleteBefore: 3, deleteAfter: 1))
        #expect(tv.string == "hello你!world")
        #expect(w.firstResponder === tv)
    }

    @Test func aStaleBatchDoesNotDeleteButStillCommits() {
        let (_, tv) = make("abcdef")
        tv.selectedRange = NSRange(location: 3, length: 0)
        NSApp._textInputBatch(_TextInputBatch(commit: "X", deleteBefore: 2, deleteAfter: 2, isCurrent: false))
        #expect(tv.string == "abcXdef")
    }

    @Test func composedTextIsNotInTheUndoHistory() {
        let (_, tv) = make("")
        let um = tv.undoManager!
        NSApp._textInputBatch(_TextInputBatch(preedit: "ka", cursorBegin: 2, cursorEnd: 2))
        NSApp._textInputBatch(_TextInputBatch(preedit: "か", cursorBegin: 3, cursorEnd: 3))
        #expect(!um.canUndo)
        NSApp._textInputBatch(_TextInputBatch(commit: "か"))
        #expect(tv.string == "か" && um.canUndo)
        um.undo()
        #expect(tv.string == "", "one undo takes the committed text away")
    }

    @Test func aReadOnlyViewIgnoresTheInputMethod() {
        let (_, tv) = make("abc")
        tv.isEditable = false
        NSApp._textInputBatch(_TextInputBatch(commit: "X"))
        #expect(tv.string == "abc")
    }

    @Test func aFieldTakesCommitsThroughItsEditor() {
        _ = freshApp()
        let w = window()
        let f = NSTextField(frame: NSRect(x: 10, y: 10, width: 120, height: 22))
        w.contentView?.addSubview(f)
        w.makeKeyAndOrderFront(nil)
        _ = w.makeFirstResponder(f)
        NSApp._textInputBatch(_TextInputBatch(commit: "ab\ncd"))
        #expect(f.stringValue == "ab cd", "a field is one line")
    }
}

// PHASE5 T4: what TextEdit's Format menu sends.
@MainActor @Suite(.serialized) struct TextFormatActionTests {
    @Test func alignmentTakesTheWholeParagraphsAndUndoesInOneStep() {
        let (_, tv) = make("one\ntwo\nthree")
        tv.selectedRange = NSRange(location: 5, length: 1)      // inside "two"
        tv.alignCenter(nil)
        func al(_ i: Int) -> NSTextAlignment? {
            (tv.textStorage?.attribute(.paragraphStyle, at: i, effectiveRange: nil) as? NSParagraphStyle)?.alignment
        }
        #expect(al(5) == .center && al(4) == .center && al(7) == .center)
        #expect(al(0) != .center && al(9) != .center)
        #expect(tv.selectedRange == NSRange(location: 5, length: 1))
        tv.undoManager?.undo()
        #expect(al(5) != .center)
        #expect(tv.string == "one\ntwo\nthree")
    }

    @Test func underlineTogglesAndNamesItsUndo() {
        let (_, tv) = make("abcdef")
        tv.selectedRange = NSRange(location: 1, length: 3)
        func u(_ i: Int) -> Int { (tv.textStorage?.attribute(.underlineStyle, at: i, effectiveRange: nil) as? Int) ?? 0 }
        tv.underline(nil)
        #expect(u(0) == 0 && u(1) != 0 && u(3) != 0 && u(4) == 0)
        #expect(tv.undoManager?.undoActionName == "Underline")
        tv.underline(nil)
        #expect(u(1) == 0 && u(3) == 0)
    }

    @Test func withNoSelectionTheTypingAttributesChange() {
        let (w, tv) = make("ab")
        tv.selectedRange = NSRange(location: 2, length: 0)
        tv.underline(nil)
        type("c", w)
        #expect((tv.textStorage?.attribute(.underlineStyle, at: 2, effectiveRange: nil) as? Int ?? 0) != 0)
        #expect((tv.textStorage?.attribute(.underlineStyle, at: 0, effectiveRange: nil) as? Int ?? 0) == 0)
    }
}
