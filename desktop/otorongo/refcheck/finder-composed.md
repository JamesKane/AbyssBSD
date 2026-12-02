<!-- SPDX-License-Identifier: BSD-2-Clause -->

# refcheck: the Finder's screens with no reference

- Verdict: **composed** (REFERENCE-SCREENS §5, step 3); no pixels judged
- Date: 2026-12-01

## Sources looked for

None of the gallery's ten `filemanager`, `trashcan` and `empty` images that
Phase 4 uses (`filemanager-1`–`4`, `trashcan`, `empty`) shows anything below;
`filemanager-5`–`7` are column view. The only alert-style dialogs are in
`logout` and `shutdownwindow-*`, which the Finder's panel follows (below).
For the rest, §5's first two steps are **not done** (a second Jaguar source;
captures from 10.2 itself): they stand at step 3, and are to be replaced
when a source is found.

## The alert, against `logout`

Measured from `logout`, and laid out so: 417 wide with 128 of content under a
blank title bar; the icon 54, 17 in and 14 down; the words from 104 in, 13
bold on baselines 26 and 43 down, the smaller line 11 on 64 and 78; the
default button's visible edge 21 in from the right, Cancel 15 to its left.
Bold is `shutdownwindow-1`'s. Compared by eye on
`oto-finderscene --alert out.png`; no pixels judged (the words, the icon and
the buttons' verified art are all there is). **Deviations:** the title bar
shows three disabled lights, where Jaguar's is blank (AppKit draws them for
any titled panel); the icon is the Finder's; the words are Otorongo's own;
more than two lines of either make the panel taller. A notice of a failure
is the same with OK alone.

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
| A full Trash in the Dock and in a drag over it | Tango's full waste basket with the Aqua pass; empty, the theme's `dock.icon.trash` | there is no reference picture of a full one |
| A window, and the desktop, while their folder is read | Empty, the status line blank, the title already the new place's; what was shown of the last place is gone. Read off the main thread, so on a disk that hangs it stays so | a choice: nothing of the last place may be chosen under this one's name |
| The Trash's window | a browser window titled "Trash", every volume's trash together | `trashcan` shows it empty |

## Deviations (deliberate, or not yet done)

- the grey ground and blue bar are drawn by the Finder, not as theme parts
- no rectangle can be dragged out to select
- no drag picture of several icons: only the first goes with the pointer
- no spring-loaded folders, and nothing moves back when a drag is refused
- ⌥ does not make a drag copy, nor ⌘ make it move: AppKit's carried drags
  don't yet take modifier keys
- a name already taken is refused, with the panel above; there is no Replace
- showing an alert clears every selection, so that a command given again
  after it closes (which may now act elsewhere) takes nothing
- a long copy shows no progress and can't be stopped
- no Undo, Put Back, Get Info, Make Alias, Clean Up or Arrange
- no menus on a secondary click
