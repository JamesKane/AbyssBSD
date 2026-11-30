# Fable's third Cocoa review (2026-11-30): the AppKit API added after the second

A read-only review of `5771f03..phase4/s3-launching`, against Apple's
documentation pages, before S3's merge. This file records its findings and
what was done with each; its numbering is the review's.

| # | Finding | State |
|---|---|---|
| 1 | A submenu's `menuDidClose` was never sent, nor one for a menu that failed to open | **Fixed** |
| 2 | Through the menu bar, submenus get no will-open or did-close, and `menuNeedsUpdate` early; `closed` goes by an index into menus that may have been rebuilt | Open: the wire needs a path to the submenu |
| 3 | A ⌘ key for an application with no window is matched in the bar's mirror and never asks `menuNeedsUpdate`. (A disabled item is still refused: the application validates before performing) | Open: better, send the key to the application |
| 4 | `makeKeyAndOrderFront` from behind forgot the window if refused | **Fixed:** it becomes main. A bare `makeKey()` still claims key while inactive: open |
| 5 | A ⌘ key validated every item, submenus repeatedly | **Fixed:** only the item pressed |
| 6 | No `numberOfItems(in:)` or `menu(_:update:at:shouldCancel:)`: a delegate using them gets an empty menu, silently | Open |
| 7 | No `menu(_:willHighlight:)` or `confinementRect(for:on:)`; `menuHasKeyEquivalent(...)` can't be spelled natively | Open |
| 8 | The untitled file was asked for on reopen only | **Fixed:** at launch too (its order against did-finish-launching unverified) |
| 9 | No `NSEvent.phase`, `momentumPhase`, `isDirectionInvertedFromDevice` | Open |
| 10 | No on/off/mixed state images | Open |
| 11 | A submenu's item loses its image in the bar | Open |
| 12 | No `yieldActivation(to:)`: a launcher can't hand over the front | Open, with `NSRunningApplication` |
| — | Unverified by any page: delegate order; whether a disabled key is swallowed; menu images shrunk to 16 pt (a Mac may not); `hasPreciseScrollingDeltas` true for a notched wheel; whether reopen deminiaturises | Unverified |
| — | The copy-from-the-bar clipboard doubt (second review, C) stands | Open: to be measured |
