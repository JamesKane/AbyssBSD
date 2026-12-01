<!-- SPDX-License-Identifier: BSD-2-Clause -->

# Fable review: what the Finder needed of AppKit (2026-12-01)

Fable reviewed the commit adding `NSImageView`, `NSTableCellView`,
`NSSegmentedControl`, `NSSearchField`, the title bar's icon, file icons and
rows dragged from tables and outlines, from the code and Apple's public pages;
it built and ran nothing.

| # | Finding | State |
|---|---|---|
| 1 | A reload during a press could select a row that had gone | **Fixed**, with a test |
| 2 | A reload under a resting drag left its target at the old rows | **Fixed**, with a test |
| 3 | The search field's pause was probably none, and leaving the field dropped a waiting search | **Fixed:** the other spelling of `Timer`; leaving sends, `abortEditing` doesn't; tested |
| 4 | With nothing to drag, a press on one of several selected rows no longer selected as before | **Fixed**, with a test |
| 5 | A table subclass couldn't override the dragging source's methods | **Fixed:** all `open` in the class, with the retargeting ones; tested |
| 6 | A momentary segment sends once, where Apple's sends at the press and again at the release | **Fixed:** it sends at the press (`selectedSegment` the one pressed) and again at the release (-1), wherever the pointer let go, as the page for `momentary` says; `indexOfSelectedItem` too. Test: `anyAreToggledAndAMomentaryOneStaysUp`. Unverified: what Apple's sends when the pointer left the segment first; the repeating actions of a continuous one aren't there |
| 7 | Only an `NSTableCellView` is given the row's value, and one set in `viewFor` is then replaced | **Fixed:** the table gives the data source's value to any view that takes one: an `NSTableCellView`, any `NSControl`, or a view that conforms to the new `NSTableCellValueReceiving` (Swift's spelling of "responds to `setObjectValue:`", which has no native probe). A nil answer leaves what the delegate set, and a view given back for reuse is cleared. Tests: `CellViewValueTests` (3). Unverified: that Apple clears a reused view's value |
| 8 | Drop marks and targets left after some ends of a drag | **Fixed** (`draggingEnded`, and the outline's retarget); a dummy session still leaves the dragged rows noted |
| 9 | `willBeginAt` named an outline's items by rows that may have moved | **Fixed** for the outline: the items are noted at the press. A table's row numbers can still be stale |
| 10 | Drop targets: the mark shows for an operation the source disallows; `setDropRow` takes any row, and an outline ignores it | **Fixed:** a drop is marked only for what the data source answered *and* the source allows (`draggingSourceOperationMask`), in a table and in an outline; `setDropRow` takes what Apple's page gives (on: -1 to the last row, -1 the whole table; above: 0 to the count) and ignores the rest, and an outline honours it (as an item and child), as it does `setDropItem` for an item it has and a child up to its count. Tests: `aDropIsMarkedOnlyForWhatTheSourceAllows` (table and outline), `setDropRowTakesOnlyWhatApplesPageAllows`, `anOutlineHonoursSetDropRowAndTakesOnlyItemsItHas`. Unverified: what Apple's does with a value outside those (ignored here); `draggingDestinationFeedbackStyle` is still not there |
| 11 | Smaller faults of the segmented control | **Fixed** |
| 12 | Members on Apple's pages that are absent | **Open:** `NSSearchFieldCell`'s two search flags, `BackgroundStyle.light`/`.dark`, `rowSizeStyle`, `draggingImageComponents`, `imageAlignment`, `indexOfSelectedItem`, `canDragRows`, `dragImageForRows`, `writeRowsWith` (compiles in a data source and is never called), `standardWindowButton(.documentIconButton)` |
| 13 | Smaller: a cell view whitens only text fields, whatever their colour; `icon(forFile:)` asks the system twice; setting `representedURL` asks on the main thread | **Fixed**, in three parts. (a) A cell view passes its background style to the cell of every control in it (any depth) and to cell views in it; a text cell whitens on a dark (emphasized) ground only if its colour is the default, as one the program coloured keeps its own (Apple's page for `NSCell.backgroundStyle`: "a text cell *might decide* to render its text white"); the table's drawn cells go through the same `cell.backgroundStyle`, not by swapping `textColor`. Black set by hand can't be told from the default. Tests: `BackgroundStyleTests` (4). (b) `icon(forFile:)` already asked once (one `stat`); `isFilePackage(atPath:)` asked twice, and now once. Test: `whatIsAtAPathIsAskedOncePerQuestion`. (c) Setting `representedURL` no longer touches the file system on the thread: the answer is asked on another and the icon is set when it arrives, only if no newer URL or icon was set meanwhile. Tests: `settingTheURLAsksNothingOnThisThread`, `aLateAnswerDoesNotOverwriteANewerIcon`. The icon follows the URL by a moment, with none between |

The rows still **Open** are members and behaviours of AppKit that the Finder
doesn't use: they are left with AppKit's other gaps, not the Finder's.

**Found consistent:** the data source signatures and which protocol each is
in, `NSDraggingSource`, the drop constants, retargeting, the title icon's
rules, `icon(forFile:)`, and non-finite coordinates.

**Found beside the review:** `stop(_:)` called from a timer already due left
`run()` waiting for ever (two test processes were found so). Fixed, with a
test.
