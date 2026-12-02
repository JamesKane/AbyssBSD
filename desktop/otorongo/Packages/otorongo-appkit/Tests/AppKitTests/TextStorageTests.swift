// SPDX-License-Identifier: BSD-2-Clause
//
// NSTextStorage: every mutator reports its edit once, edits merge between
// beginEditing and endEditing, and AppKit's own values (fonts, colours,
// paragraph styles) sit in neighbouring runs, which Foundation's attributed
// string can't do for a Swift class without the attribute-value base
// (spike P5.0a).

import Testing
@testable @_spi(Otorongo) import AppKit

@MainActor
private final class Spy: NSTextStorageDelegate {
    struct Edit: Equatable { var mask: NSTextStorageEditActions; var range: NSRange; var delta: Int }
    var will: [Edit] = [], did: [Edit] = []
    func textStorage(_ t: NSTextStorage, willProcessEditing m: NSTextStorageEditActions, range r: NSRange, changeInLength d: Int) {
        will.append(Edit(mask: m, range: r, delta: d))
    }
    func textStorage(_ t: NSTextStorage, didProcessEditing m: NSTextStorageEditActions, range r: NSRange, changeInLength d: Int) {
        did.append(Edit(mask: m, range: r, delta: d))
    }
}

@MainActor private func storage(_ s: String = "Hello world") -> (NSTextStorage, Spy) {
    let t = NSTextStorage(string: s)
    let spy = Spy()
    t.delegate = spy
    return (t, spy)
}

@MainActor @Suite struct TextStorageTests {
    @Test func replacingCharactersIsReportedOnceWithItsDelta() {
        let (t, spy) = storage()
        t.replaceCharacters(in: NSRange(location: 0, length: 5), with: "Goodbye")
        #expect(t.string == "Goodbye world")
        #expect(spy.did == [.init(mask: [.editedCharacters, .editedAttributes], range: NSRange(location: 0, length: 7), delta: 2)])
        #expect(spy.will == spy.did)
        #expect(t.editedMask.isEmpty && t.changeInLength == 0)
    }

    @Test func eachDerivedMutatorIsReported() {
        let (t, spy) = storage("abc")
        t.append(NSAttributedString(string: "d"))
        t.insert(NSAttributedString(string: "X"), at: 0)
        t.deleteCharacters(in: NSRange(location: 1, length: 2))
        t.addAttribute(.underlineStyle, value: 1, range: NSRange(location: 0, length: 2))
        t.removeAttribute(.underlineStyle, range: NSRange(location: 0, length: 2))
        t.setAttributes([.underlineStyle: 2], range: NSRange(location: 0, length: 1))
        t.addAttributes([.kern: 1.0], range: NSRange(location: 0, length: 1))
        t.setAttributedString(NSAttributedString(string: "new"))
        #expect(t.string == "new")
        #expect(spy.did.count == 8, "one report per call, not one per primitive it might use")
        #expect(spy.did[0] == .init(mask: [.editedCharacters, .editedAttributes], range: NSRange(location: 3, length: 1), delta: 1))
        #expect(spy.did[2].delta == -2 && spy.did[2].range == NSRange(location: 1, length: 0))
        #expect(spy.did[3] == .init(mask: .editedAttributes, range: NSRange(location: 0, length: 2), delta: 0))
    }

    @Test func editsBetweenBeginAndEndMergeIntoOneProcessing() {
        let (t, spy) = storage("0123456789")
        t.beginEditing()
        t.replaceCharacters(in: NSRange(location: 2, length: 1), with: "ab")      // +1
        t.replaceCharacters(in: NSRange(location: 6, length: 1), with: "")        // -1
        t.addAttribute(.kern, value: 2.0, range: NSRange(location: 0, length: 2))
        #expect(spy.did.isEmpty, "nothing is processed inside the bracket")
        t.endEditing()
        #expect(spy.did.count == 1)
        #expect(spy.did[0].delta == 0)
        #expect(spy.did[0].mask == [.editedCharacters, .editedAttributes])
        let r = spy.did[0].range
        #expect(r.location == 0 && NSMaxRange(r) >= 6, "covers every change: \(r)")
    }

    @Test func nestedBracketsProcessOnlyAtTheOutermostEnd() {
        let (t, spy) = storage()
        t.beginEditing(); t.beginEditing()
        t.append(NSAttributedString(string: "!"))
        t.endEditing()
        #expect(spy.did.isEmpty)
        t.endEditing()
        #expect(spy.did.count == 1)
    }

    @Test func aDelegateMayEditAttributesWhileProcessing() {
        final class Styler: NSTextStorageDelegate {
            func textStorage(_ t: NSTextStorage, willProcessEditing m: NSTextStorageEditActions, range r: NSRange, changeInLength d: Int) {
                t.addAttribute(.foregroundColor, value: NSColor.red, range: NSRange(location: 0, length: t.length))
            }
        }
        let styler = Styler()
        let t = NSTextStorage(string: "abc")
        t.delegate = styler
        t.replaceCharacters(in: NSRange(location: 0, length: 0), with: "x")
        #expect(t.attribute(.foregroundColor, at: 0, effectiveRange: nil) as? NSColor == NSColor.red)
        #expect(t.string == "xabc")
    }

    @Test func fontsColoursAndStylesKeepTheirOwnRuns() {
        let t = NSTextStorage(string: "regular bold regular")
        let plain = NSFont.systemFont(ofSize: 13), bold = NSFont.boldSystemFont(ofSize: 13)
        t.addAttribute(.font, value: plain, range: NSRange(location: 0, length: 20))
        t.addAttribute(.font, value: bold, range: NSRange(location: 8, length: 4))
        t.addAttribute(.foregroundColor, value: NSColor.red, range: NSRange(location: 0, length: 7))
        t.addAttribute(.foregroundColor, value: NSColor(calibratedRed: 1, green: 0, blue: 0, alpha: 1), range: NSRange(location: 7, length: 3))
        let style = NSMutableParagraphStyle(); style.alignment = .center
        t.addAttribute(.paragraphStyle, value: style, range: NSRange(location: 0, length: 20))
        var r = NSRange()
        let all = NSRange(location: 0, length: 20)
        _ = t.attribute(.font, at: 9, longestEffectiveRange: &r, in: all)
        #expect(r == NSRange(location: 8, length: 4))
        _ = t.attribute(.foregroundColor, at: 0, longestEffectiveRange: &r, in: all)
        #expect(r == NSRange(location: 0, length: 10), "two equal colours, two instances: one run")
        #expect((t.attribute(.paragraphStyle, at: 5, effectiveRange: nil) as? NSParagraphStyle)?.alignment == .center)
    }

    @Test func layoutManagersAreToldAndNotRetainedTwice() {
        final class Counting: NSLayoutManager {
            var told = 0
            override func processEditing(for textStorage: NSTextStorage, edited editMask: NSTextStorageEditActions,
                                         range newCharRange: NSRange, changeInLength delta: Int, invalidatedRange: NSRange) {
                told += 1
            }
        }
        let t = NSTextStorage(string: "abc")
        let lm = Counting()
        t.addLayoutManager(lm); t.addLayoutManager(lm)
        #expect(t.layoutManagers.count == 1)
        t.append(NSAttributedString(string: "d"))
        #expect(lm.told == 1)
        t.removeLayoutManager(lm)
        t.append(NSAttributedString(string: "e"))
        #expect(lm.told == 1)
    }

    @Test func aParagraphStyleCopiesAndMutatesIndependently() {
        let m = NSMutableParagraphStyle()
        m.headIndent = 10; m.addTabStop(NSTextTab(textAlignment: .left, location: 72))
        let frozen = m.copy() as? NSParagraphStyle
        m.headIndent = 20
        #expect(frozen?.headIndent == 10 && frozen?.tabStops.count == 1)
        #expect(!(frozen is NSMutableParagraphStyle))
        let again = (frozen?.mutableCopy() as? NSMutableParagraphStyle)
        #expect(again?.isEqual(frozen) == true)
        again?.alignment = .right
        #expect(again?.isEqual(frozen) == false)
    }
}
