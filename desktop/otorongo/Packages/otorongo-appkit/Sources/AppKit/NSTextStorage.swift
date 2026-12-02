// SPDX-License-Identifier: BSD-2-Clause
//
// NSTextStorage (PHASE5 T1): the attributed string the text system edits,
// and the one that tells its layout managers what changed.
//
// It keeps the characters and runs in the stock `NSMutableAttributedString`
// (the superclass), which is why every reader works unchanged. What a
// subclass of the stock class must not rely on is that its derived mutators
// (`append`, `insert`, `deleteCharacters`, `addAttribute`, ...) call the
// primitives: on this Foundation they don't (spike P5.0a). So every mutator is
// overridden here, does its change through `super`, and reports it once.
//
// Editing is bracketed: a change is "edited" (what kind, which range, how
// much longer or shorter), the edits of a `beginEditing`/`endEditing` pair
// are merged, and `processEditing()` runs once at the end, telling the
// delegate and the layout managers.
//
// Not supported, and refused loudly rather than half-done: `mutableString`
// (an edit through it can't be seen), and lazy attribute fixing
// (`fixesAttributesLazily`). Threading: edits must happen on the main thread,
// where the layout managers are.

/// Told before and after an edit is processed (Apple's spelling).
public protocol NSTextStorageDelegate: AnyObject {
    @MainActor func textStorage(_ textStorage: NSTextStorage, willProcessEditing editedMask: NSTextStorageEditActions,
                                range editedRange: NSRange, changeInLength delta: Int)
    @MainActor func textStorage(_ textStorage: NSTextStorage, didProcessEditing editedMask: NSTextStorageEditActions,
                                range editedRange: NSRange, changeInLength delta: Int)
}

extension NSTextStorageDelegate {
    @MainActor public func textStorage(_ textStorage: NSTextStorage, willProcessEditing editedMask: NSTextStorageEditActions,
                                       range editedRange: NSRange, changeInLength delta: Int) {}
    @MainActor public func textStorage(_ textStorage: NSTextStorage, didProcessEditing editedMask: NSTextStorageEditActions,
                                       range editedRange: NSRange, changeInLength delta: Int) {}
}

extension NSTextStorage {
    public typealias EditActions = NSTextStorageEditActions
    public static let willProcessEditingNotification = Notification.Name("NSTextStorageWillProcessEditingNotification")
    public static let didProcessEditingNotification = Notification.Name("NSTextStorageDidProcessEditingNotification")
}

/// The storage handed to the main actor: edits happen on the main thread (the
/// file header), so the hop only changes the compiler's view.
private struct OnMain: @unchecked Sendable { let storage: NSTextStorage }
private struct OnLM: @unchecked Sendable { let lm: NSLayoutManager }

#if OTO_OBJC
@objc(NSTextStorage) @objcMembers
#endif
open class NSTextStorage: NSMutableAttributedString {
    open weak var delegate: (any NSTextStorageDelegate)?
    public private(set) var layoutManagers: [NSLayoutManager] = []

    /// What the edit being processed did: valid inside `processEditing`.
    public private(set) var editedMask: NSTextStorageEditActions = []
    public private(set) var editedRange = NSRange(location: NSNotFound, length: 0)
    public private(set) var changeInLength = 0
    private var editCount = 0

    // MARK: Initialisers (the stock class's)

    public override init(string str: String) { super.init(string: str) }
    /// Not the stock `init(string:attributes:)`: with an `NSDate`-based value
    /// it stores something that a later `addAttribute` over part of the text
    /// does not replace (spike P5.0a, "what the limit is"). `setAttributes`
    /// stores it properly.
    public override init(string str: String, attributes attrs: [NSAttributedString.Key: Any]?) {
        super.init(string: str)
        if let attrs, !attrs.isEmpty, !str.isEmpty { super.setAttributes(attrs, range: NSRange(location: 0, length: str.utf16.count)) }
    }
    public convenience override init(attributedString attrStr: NSAttributedString) {
        self.init(string: attrStr.string)
        super.setAttributedString(attrStr)
    }
    public required init?(coder: NSCoder) { fatalError("a text storage is not coded") }
    public convenience init() { self.init(string: "") }

    // MARK: Layout managers

    open func addLayoutManager(_ aLayoutManager: NSLayoutManager) {
        guard !layoutManagers.contains(where: { $0 === aLayoutManager }) else { return }
        layoutManagers.append(aLayoutManager)
        let me = OnMain(storage: self), lm = OnLM(lm: aLayoutManager)
        MainActor.assumeIsolated { lm.lm._storageAttached(me.storage) }
    }

    open func removeLayoutManager(_ aLayoutManager: NSLayoutManager) {
        layoutManagers.removeAll { $0 === aLayoutManager }
        let me = OnMain(storage: self), lm = OnLM(lm: aLayoutManager)
        MainActor.assumeIsolated { lm.lm._storageDetached(me.storage) }
    }

    // MARK: Editing

    open override func beginEditing() { editCount += 1 }

    open override func endEditing() {
        precondition(editCount > 0, "NSTextStorage: endEditing without beginEditing")
        editCount -= 1
        if editCount == 0, !editedMask.isEmpty { processEditing() }
    }

    /// Records an edit. `range` is in the text as it is after the edit; the
    /// edited range is the union of what was reported since the last
    /// processing, kept in post-edit coordinates.
    open func edited(_ editedMask: NSTextStorageEditActions, range editedRange: NSRange, changeInLength delta: Int) {
        beginEditing()
        if self.editedMask.isEmpty || self.editedRange.location == NSNotFound {
            self.editedRange = editedRange
        } else {
            // Earlier edits are before or overlap this one; the range is
            // widened to cover both, with the earlier range moved by this
            // edit's delta where it lies after it.
            let a = self.editedRange
            let start = min(a.location, editedRange.location)
            let aEnd = a.location >= editedRange.location + editedRange.length - delta ? a.location + a.length + delta : a.location + a.length
            let end = max(aEnd, editedRange.location + editedRange.length)
            self.editedRange = NSRange(location: start, length: max(0, end - start))
        }
        self.editedMask.formUnion(editedMask)
        changeInLength += delta
        endEditing()
    }

    /// Fixes attributes (nothing to fix yet), tells the delegate, then the
    /// layout managers, then the delegate again, and clears the record.
    open func processEditing() {
        // Held open: what the delegate edits is merged into the record, and
        // doesn't start another processing.
        editCount += 1
        defer { editCount -= 1 }
        let mask = editedMask, range = editedRange, delta = changeInLength
        NotificationCenter.default.post(name: NSTextStorage.willProcessEditingNotification, object: self)
        let me = OnMain(storage: self)
        MainActor.assumeIsolated { me.storage.delegate?.textStorage(me.storage, willProcessEditing: mask, range: range, changeInLength: delta) }
        // The delegate may edit attributes, which widens the record.
        let mask2 = editedMask, range2 = editedRange, delta2 = changeInLength
        MainActor.assumeIsolated {
            let st = me.storage
            for lm in st.layoutManagers {
                lm.processEditing(for: st, edited: mask2, range: range2, changeInLength: delta2,
                                  invalidatedRange: range2)
            }
            st.delegate?.textStorage(st, didProcessEditing: mask2, range: range2, changeInLength: delta2)
        }
        NotificationCenter.default.post(name: NSTextStorage.didProcessEditingNotification, object: self)
        editedMask = []; editedRange = NSRange(location: NSNotFound, length: 0); changeInLength = 0
    }

    // MARK: Mutators: each does its change in the superclass, and reports it.

    /// True while a mutator's change runs in the superclass: the stock
    /// `append` and `insert` reach the overridden `replaceCharacters` on this
    /// Foundation (and others may), so a call made from inside one is part of
    /// it and is not reported again.
    private var inSuper = false

    private func change(mask: NSTextStorageEditActions, range: () -> NSRange, delta: Int,
                        _ body: () -> Void) {
        if inSuper { body(); return }
        beginEditing()
        inSuper = true
        body()
        inSuper = false
        edited(mask, range: range(), changeInLength: delta)
        endEditing()
    }

    open override func replaceCharacters(in range: NSRange, with str: String) {
        change(mask: [.editedCharacters, .editedAttributes],
               range: { NSRange(location: range.location, length: str.utf16.count) },
               delta: str.utf16.count - range.length) { super.replaceCharacters(in: range, with: str) }
    }

    open override func replaceCharacters(in range: NSRange, with attrString: NSAttributedString) {
        change(mask: [.editedCharacters, .editedAttributes],
               range: { NSRange(location: range.location, length: attrString.length) },
               delta: attrString.length - range.length) { super.replaceCharacters(in: range, with: attrString) }
    }

    open override func setAttributes(_ attrs: [NSAttributedString.Key: Any]?, range: NSRange) {
        change(mask: .editedAttributes, range: { range }, delta: 0) { super.setAttributes(attrs, range: range) }
    }

    open override func addAttribute(_ name: NSAttributedString.Key, value: Any, range: NSRange) {
        change(mask: .editedAttributes, range: { range }, delta: 0) { super.addAttribute(name, value: value, range: range) }
    }

    open override func addAttributes(_ attrs: [NSAttributedString.Key: Any], range: NSRange) {
        change(mask: .editedAttributes, range: { range }, delta: 0) { super.addAttributes(attrs, range: range) }
    }

    open override func removeAttribute(_ name: NSAttributedString.Key, range: NSRange) {
        change(mask: .editedAttributes, range: { range }, delta: 0) { super.removeAttribute(name, range: range) }
    }

    open override func deleteCharacters(in range: NSRange) {
        change(mask: [.editedCharacters, .editedAttributes], range: { NSRange(location: range.location, length: 0) },
               delta: -range.length) { super.deleteCharacters(in: range) }
    }

    open override func append(_ attrString: NSAttributedString) {
        let at = length
        change(mask: [.editedCharacters, .editedAttributes], range: { NSRange(location: at, length: attrString.length) },
               delta: attrString.length) { super.append(attrString) }
    }

    open override func insert(_ attrString: NSAttributedString, at loc: Int) {
        change(mask: [.editedCharacters, .editedAttributes], range: { NSRange(location: loc, length: attrString.length) },
               delta: attrString.length) { super.insert(attrString, at: loc) }
    }

    open override func setAttributedString(_ attrString: NSAttributedString) {
        let old = length
        change(mask: [.editedCharacters, .editedAttributes], range: { NSRange(location: 0, length: attrString.length) },
               delta: attrString.length - old) { super.setAttributedString(attrString) }
    }

    // MARK: Reading attribute dictionaries

    // Foundation's dictionary-returning readers turn an `NSDate`-based value
    // (every AppKit attribute value) into a plain `Date`; the per-key reader
    // returns the object itself. These rebuild the dictionaries from the
    // per-key reader, so `storage.attributes(at: 0)[.font] as? NSFont` works
    // as on a Mac. A stock `NSAttributedString` can't be fixed this way: see
    // the spike report (P5.0a, "what the limit is").
    open override func attributes(at location: Int, effectiveRange range: NSRangePointer?) -> [NSAttributedString.Key: Any] {
        var eff = NSRange()
        let raw = unsafe super.attributes(at: location, effectiveRange: &eff)
        unsafe range?.pointee = eff
        var out: [NSAttributedString.Key: Any] = [:]
        for k in raw.keys { out[k] = unsafe super.attribute(k, at: location, effectiveRange: nil) ?? raw[k] }
        return out
    }

    open override func attributedSubstring(from range: NSRange) -> NSAttributedString {
        let piece = NSTextStorage(string: String(string.utf16[string.utf16.index(string.utf16.startIndex, offsetBy: range.location)..<string.utf16.index(string.utf16.startIndex, offsetBy: NSMaxRange(range))])!)
        var at = range.location
        while at < NSMaxRange(range) {
            var eff = NSRange()
            let a = unsafe attributes(at: at, effectiveRange: &eff)
            let end = min(NSMaxRange(range), NSMaxRange(eff))
            unsafe piece.setAttributes(a, range: NSRange(location: at - range.location, length: end - at))
            at = max(end, at + 1)
        }
        return piece
    }

    open override func enumerateAttributes(in enumerationRange: NSRange, options opts: NSAttributedString.EnumerationOptions = [],
                                           using block: ([NSAttributedString.Key: Any], NSRange, UnsafeMutablePointer<ObjCBool>) -> Void) {
        var runs: [(NSRange, [NSAttributedString.Key: Any])] = []
        var at = enumerationRange.location
        let end = NSMaxRange(enumerationRange)
        while at < end {
            var eff = NSRange()
            let a = unsafe attributes(at: at, effectiveRange: &eff)
            let hi = min(end, NSMaxRange(eff))
            runs.append((NSRange(location: at, length: hi - at), a))
            at = max(hi, at + 1)
        }
        if opts.contains(.reverse) { runs.reverse() }
        var stop = ObjCBool(false)
        for (r, a) in runs {
            unsafe withUnsafeMutablePointer(to: &stop) { p in unsafe block(a, r, p) }
            if stop.boolValue { break }
        }
    }

    open override var mutableString: NSMutableString {
        fatalError("NSTextStorage.mutableString is not supported: an edit through it can't be seen (use replaceCharacters)")
    }
}
