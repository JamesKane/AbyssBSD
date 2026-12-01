<!-- SPDX-License-Identifier: BSD-2-Clause -->

# refcheck: the Finder's screens with no reference

- Verdict: **composed** (REFERENCE-SCREENS §5, step 3); no pixels judged
- Date: 2026-12-01

## Sources looked for

None of the gallery's ten `filemanager`, `trashcan` and `empty` images that
Phase 4 uses (`filemanager-1`–`4`, `trashcan`, `empty`) shows anything below;
`filemanager-5`–`7` are column view. The only alert-style dialogs are in
`logout` and `shutdownwindow-*`. **Not done:** §5's first two steps for these
(a second Jaguar source; captures from 10.2 itself). Each is to be replaced
when one is found.

## What is composed

| Screen or state | As composed | From |
|---|---|---|
| A selected icon, in a window | a grey ground (black at 12%) behind the picture, the name white on a blue bar | the selection blue is near the list's; the ground is a choice |
| A selected icon, on the desktop | as above, the ground at 20% | the same |
| The folder a drag rests on | the same look as selected | a choice |
| A selected list row | `NSTableView`'s own | the verified table parts |
| A name being edited | a 12-point text field over the name, its text selected; 19 high; on the desktop 120 wide, in icon view the cell less 14 each side | the verified text field |
| A long name | cut in the middle in a window, at the end on the desktop | a choice |
| The desktop's second icon and after | 80 down to the next, then a column to the left, 100 over ([finder-desktop.md](finder-desktop.md)) | a choice |
| Icons put somewhere | where they were let go; the rest fill the grid, passing those by | Jaguar's arrangement without "keep arranged" |
| Empty Trash, asking | a 420 × 130 titled panel: the question bold in two lines, a smaller line under it, Cancel and OK at the right, OK the default | the verified buttons and labels, in `shutdownwindow`'s manner |
| An operation that failed | the same panel with OK alone | the same |
| A full Trash in the Dock and in a drag over it | Tango's full waste basket with the Aqua pass; empty, the theme's `dock.icon.trash` | there is no reference picture of a full one |
| The Trash's window | a browser window titled "Trash", every volume's trash together | `trashcan` shows it empty |

## Deviations (deliberate, or not yet done)

- the grey ground and blue bar are drawn by the Finder, not as theme parts
- no rectangle can be dragged out to select
- no drag picture of several icons: only the first goes with the pointer
- no spring-loaded folders, and nothing moves back when a drag is refused
- ⌥ does not make a drag copy, nor ⌘ make it move: AppKit's carried drags
  don't yet take modifier keys
- a name already taken is refused, with the panel above; there is no Replace
- a long copy shows no progress and can't be stopped
- no Undo, Put Back, Get Info, Make Alias, Clean Up or Arrange
- no menus on a secondary click
