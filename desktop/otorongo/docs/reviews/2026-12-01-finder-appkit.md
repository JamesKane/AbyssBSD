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
| 7 | Only an `NSTableCellView` is given the row's value, and one set in `viewFor` is then replaced | **Fixed:** the table gives the data source's value to any view that takes one: an `NSTableCellView`, any `NSControl`, or a view that conforms to the new `NSTableCellValueReceiving` (Swift's spelling of "responds to `setObjectValue:`", which has no native probe). A nil answer leaves what the delegate set, and a view given back for reuse loses only the value the table gave it, so one the delegate filled itself comes back as it was. Tests: `CellViewValueTests` (4). Unverified: that Apple clears a reused view's value. `NSTableCellValueReceiving` isn't Apple's name |
| 8 | Drop marks and targets left after some ends of a drag | **Fixed** (`draggingEnded`, and the outline's retarget); a dummy session still leaves the dragged rows noted |
| 9 | `willBeginAt` named an outline's items by rows that may have moved | **Fixed** for the outline: the items are noted at the press. A table's row numbers can still be stale |
| 10 | Drop targets: the mark shows for an operation the source disallows; `setDropRow` takes any row, and an outline ignores it | **Fixed:** a drop is marked only for what the data source answered *and* the source allows (`draggingSourceOperationMask`), in a table and in an outline; `setDropRow` takes what Apple's page gives (on: -1 to the last row, -1 the whole table; above: 0 to the count) and ignores the rest, and an outline honours it (as an item and child), as it does `setDropItem` for an item it has and a child up to its count. Tests: `aDropIsMarkedOnlyForWhatTheSourceAllows` (table and outline), `setDropRowTakesOnlyWhatApplesPageAllows`, `anOutlineHonoursSetDropRowAndTakesOnlyItemsItHas`. Unverified: what Apple's does with a value outside those (ignored here); `draggingDestinationFeedbackStyle` was added later (see the end) |
| 11 | Smaller faults of the segmented control | **Fixed** |
| 12 | Members on Apple's pages that are absent | **Fixed**, each with behaviour: **`NSSearchFieldCell`'s flags**: the cell holds `sendsWholeSearchString` and `sendsSearchStringImmediately` and the field covers for it (`theSearchCellHoldsTheTwoFlagsTheFieldCoversFor`; the field's behaviour was tested already). **`BackgroundStyle.light`/`.dark`**: Apple's pages have them as static properties (a light ground takes dark content, a dark one light), as here, and the cells whiten by them. **Unverified:** that they are `.normal` and `.emphasized`, which they are made equal to here: the pages say only that a table drawing a selected row sets a cell's style to dark, and that emphasized is for selection (`lightAndDarkAreTheOldNamesOfNormalAndEmphasized`). **`rowSizeStyle`**, `effectiveRowSizeStyle`, `NSTableView.RowSizeStyle` and `NSTableCellView.rowSizeStyle`: custom rows take `rowHeight`, the others a height of the style's, and cell views are told the effective style (`theRowSizeStyleSaysHowTallTheRowsAre`, `aCellViewIsToldTheEffectiveRowSizeStyle`); **unverified**: the heights 20, 25 and 32 (the pages give none) and that the default is the medium one. **`draggingImageComponents`** with `NSDraggingImageComponent`, `ImageComponentKey` (`.icon`, `.label`) and the item's `imageComponentsProvider`/`imageComponents`: a cell view gives its picture and its text, and a dragged row's image is made of them, replacing the old first-picture-only one (`aCellViewGivesItsPictureAndItsTextForADrag`). **`imageAlignment`**: nine places, top meaning the top seen (`aPictureGoesWhereItsAlignmentSays`). **`indexOfSelectedItem`**: it is `NSSegmentedControl`'s (`NSPopUpButton` had it); added, tested with row 6. **`canDragRows(with:at:)`**: asked with the rows and the press before any drag, false refuses it (`canDragRowsMayRefuseADragAndIsToldTheRowsAndThePress`). **`dragImageForRows`**: the older way's drag image, the cells' pictures stacked, overridable (`theOlderWayWritesTheRowsAndTheTableAsksForTheImage`, `theDefaultImageIsMadeOfTheRowsCells`); the offset is not used. **`writeRowsWith`** (and an outline's `writeItems`): called with the emptied drag pasteboard before the drag, whose pasteboard the drag then keeps; not called where `pasteboardWriterForRow` is implemented (the default's answer is told apart from an implementation's: one that gave none for a row has refused it), and not while a drag is under way (`theOlderWayIsNotCalledWhereTheNewerIsImplemented`, `theOlderWayIsRefusedByItsDataSourceAndBeforeItIsAsked`, `anOutlineHasTheOlderWayToo`). **`standardWindowButton(.documentIconButton)`**: for a titled window, the title's picture as an `NSButton` (`NSButton` gained `image`): its `image` is the icon, as Apple's page for `representedURL` customises it, and it is hidden without one; the other buttons answer nil, as the frame draws them (`theDocumentIconButtonIsTheTitlesPicture`) |
| 13 | Smaller: a cell view whitens only text fields, whatever their colour; `icon(forFile:)` asks the system twice; setting `representedURL` asks on the main thread | **Fixed**, in three parts. (a) A cell view passes its background style to the cell of every control in it (any depth) and to cell views in it; a text cell whitens on a dark (emphasized) ground only if its colour is the default, as one the program coloured keeps its own (Apple's page for `NSCell.backgroundStyle`: "a text cell *might decide* to render its text white"); the table's drawn cells go through the same `cell.backgroundStyle`, not by swapping `textColor`. Black set by hand can't be told from the default. Tests: `BackgroundStyleTests` (4). (b) `icon(forFile:)` already asked once (one `stat`); `isFilePackage(atPath:)` asked twice, and now once. Test: `whatIsAtAPathIsAskedOncePerQuestion`. (c) Setting `representedURL` no longer touches the file system on the thread: the answer is asked on another and the icon is set when it arrives, only if no newer URL or icon was set meanwhile. Tests: `settingTheURLAsksNothingOnThisThread`, `aLateAnswerDoesNotOverwriteANewerIcon`. The icon follows the URL by a moment, with none between |

Rows 6, 7, 10, 12 and 13, left **Open** as members and behaviours the Finder
doesn't use, were closed on `phase4/s5-appkit-gaps` (2026-12-01), each from
Apple's public pages and with tests. What stays out is listed in the headers
of `NSTableDragging.swift`, `NSSegmentedControl.swift` and
`NSWorkspace.swift`: among it `draggingDestinationFeedbackStyle`, a
continuous segmented control's repeating action, and what is marked
**unverified** above.

**Second review of the same branch (2026-12-01), fixed:**

- A view-based table redrew for ever: telling the controls in each cell view
  their row's ground marked them to be drawn at every draw. Only a change
  marks now (`drawingCellViewsDoesNotAskForAnotherDraw`, for a bare control
  and for a view holding one).
- The older drag's image trapped on a tall selection: it is now of the rows
  on show, within 4096 points either way, and the data source isn't asked
  for the rest (`aVeryTallSelectionMakesALimitedImage`, 5000 rows selected).
- A bezelled text cell, or one that draws its own background, is on its own
  ground in a selected row (`interiorBackgroundStyle`), so its text isn't
  white on white (`aCellWithItsOwnGroundIsNotOnTheRowsGround`).
- `representedURL` doesn't blank the icon between two files and keeps one
  lookup in flight per window, asking for the latest when it answers
  (`oneAskingIsOutAtATimeAndTheLatestIsWhatIsAskedNext`).
- `standardWindowButton(.documentIconButton)` is nil without a picture (the
  button isn't in the window's hierarchy then, which is Apple's nil) and a
  program's `isHidden` is kept (`theDocumentIconButtonIsTheTitlesPictureWhileThereIsOne`).
  **Known difference:** the close, miniaturize, zoom and toolbar buttons
  are the frame's and answer nil, so code that customises them finds none.
- An `NSImageView` as a cell view takes the data source's image as its
  `objectValue` (`anImageViewAsACellViewShowsTheImageTheDataSourceGives`);
  **unverified**, Apple's pages don't say. Every `NSControl` being given the
  row's value is likewise this port's reading of the pages for `objectValue`
  and `viewFor`, not stated by them.
- The test counting file-system lookups counts those of its own thread
  (`whatIsAtAPathIsAskedOncePerQuestion`), not a global other threads add to.

**Third review (2026-12-01), fixed:** the document icon button is there as
soon as a file is represented, whose icon is still on its way, so the page's
own recipe (set the URL, then the button's image) works on a window's first
URL, and the program's picture sticks past the late answers, even with a
second URL's asking waiting behind the first (the stamp is taken when the URL
is set: `aCustomIconSetRightAfterTheURLSticks`). A program hiding the button
now hides the frame's picture too. The older drag's frame starts at the same
row as its image (the first on show). The deadline-thread test counts its own
reply's thread, not a process-wide count.

**Unverified values and names added with these rows** (Apple's public pages
don't give them; each is marked where it is declared): the raw values of
`NSApplication.DelegateReply`, `NSImageAlignment`, `NSTableView.RowSizeStyle`
and `NSWindow.ButtonType` (`CAppKit.h`); the strings of
`NSDraggingItem.ImageComponentKey.icon` and `.label`; the small, medium and
large row heights (20, 25, 32) and that `.default` means medium;
`BackgroundStyle.light`/`.dark` as `.normal`/`.emphasized`; and what
`setDropRow` and `setDropItem` do with values outside the ranges the pages
give. `NSTableCellValueReceiving` is this port's spelling of "responds to
`setObjectValue:`", not an Apple name. `NSButton.image` is drawn only on a
borderless button. The drag image tests check sizes and which components
are made, not how the label looks.

**Found consistent:** the data source signatures and which protocol each is
in, `NSDraggingSource`, the drop constants, retargeting, the title icon's
rules, `icon(forFile:)`, and non-finite coordinates.

**Found beside the review:** `stop(_:)` called from a timer already due left
`run()` waiting for ever (two test processes were found so). Fixed, with a
test.

**Taken up on `phase4/s5-appkit-extras` (2026-12-01)**, each from Apple's
public pages, with tests: row 6's repeating actions of a continuous momentary
segment (fixed; the select modes don't repeat, as no page says they do;
**unverified** delay 0.3 s and interval 0.05 s) and row 10's
`draggingDestinationFeedbackStyle` (fixed: property, enum, default `.regular`,
`.none` hides the mark; regular, source list and gap draw alike, and the
switch to source list with the highlight style isn't there; the raw values are
**unverified**). Detail in `2026-12-01-opening.md`, which also records `NSAlert`
and its modal loop, the alert on a failed open (not done: the pages don't
say there is one) and the test of the real open path through `lsd`.

The second review of that branch (modal loop, alert, continuous segment) is
answered in `2026-12-01-opening.md`.
