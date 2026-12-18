<!-- SPDX-License-Identifier: BSD-2-Clause -->

# Fable's review of the table and outline views (2026-11-30)

A read-only review of `NSTableView`, `NSTableColumn`, `NSTableHeaderView`,
`NSTableHeaderCell` and `NSOutlineView` on `phase4/s5-views`, against Apple's
documentation pages and by reading the code, before the branch's merge. This
file records its findings and what was done with each; its numbering is the
review's. Each one fixed has a test that failed first.

| # | Finding | State |
|---|---|---|
| A1 | A click on a text field in a cell view sent neither action: the field passed the press to the table and kept the release and the drag | **Fixed:** with nothing to edit it passes those on too |
| A2 | A reload while `expandItem(_:expandChildren:)` ran trapped on a node's `unowned` parent | **Fixed:** the parent is weak; what is left of the old tree is dropped, and the expansion goes on in the new one while it gets further. A reload from inside the data source is guarded the same way (not tested) |
| B1 | Rows are counted when the data source is set, not at first display: an application that fills its model afterwards without `reloadData()` shows nothing, and its data source is asked early. That a Mac waits is from memory | Open |
| B2 | A hidden column's cell views stayed on screen | **Fixed** |
| B3 | `clickedRow` could be a row a reload had taken away by the release | **Fixed:** -1 then (a row that now has another item keeps its number) |
| B4 | Far or non-finite coordinates trapped in `rows(in:)`, `row(at:)` and a drag. Also: `selectAll` makes and asks about every row, however many | **Fixed** but for `selectAll` |
| B5 | An outline holds expanded items that have left the data source, across reloads, and one equal to such an item comes back expanded | Open (now in the file header) |
| B6 | An item that is neither `Hashable` nor an object traps, so `[String: Any]` and `[Any]` trees do: wrap them in a class | Deliberate, recorded (PHASE4 S5.3) |
| D1 | **No `NSTableCellView`** (nor row views): the usual view-based delegate doesn't compile, and text in a cell view stays black on the focused selection | Open: wanted before the Finder |
| D2 | Properties applications set routinely don't exist, so source that sets them doesn't compile (column reordering, resizing and selection, type select, autoresizing, grid, autosave, sort indicator images, and others) | Open |
| D3 | A file browser would miss: insert, remove and move of rows and items (a reload keeps the selection by row number); a contextual menu; Home, End, the page keys and Return; the drawing hooks a subclass overrides | Open: with the Finder (S5.6) |
| E | A column may be added twice, or to two tables; `outlineTableColumn` falls back to the first column (Apple's may be nil, from memory) | Open; unverified |

In what the review read, no existing signature differed from Apple's pages
(it read under half of `NSTableView`'s). Afterwards the declarations of
`NSTableView`, `NSTableColumn`, `NSTableHeaderView` and `NSOutlineView` were
compared by script with the member lists of those class pages: names,
argument labels and written types match (`Notification.Name` for Apple's
`NSNotification.Name`). Not compared: a property's type where it is left to
its initial value, whether it can be set, isolation, overrides, and
`NSTableHeaderCell`.

A delegate or data source
method that isn't declared here compiles in an application and is never
called: among those likely to be written, `heightOfRow`,
`selectionIndexesForProposedSelection`, `shouldEdit`, `isGroupRow`,
`rowViewForRow`, `tableViewSelectionIsChanging`, the outline's group and
height methods, and the data source's editing and dragging ones.
