<!-- SPDX-License-Identifier: BSD-2-Clause -->

# refcheck: the Finder's browser windows

- Verdict: **PASS with accepted regions,** all five scenes
- Date: 2026-12-01
- References: `filemanager-1` (computer), `-2` (icons), `-3` (list), `-4`
  (list, a folder open), `trashcan`
- Scenes: `scenes/finder-*@*.plist`, each a real `BrowserWindow` of
  `oto-finderscene`'s, captured through the WindowServer. The scene gives it
  the references' files, names and dates; the crop is the window, 615 × 428
  (its shadow isn't judged here).

## What the scenes judge

The window's size and bands, the toolbar's and status bar's grounds and
lines, the toolbar divider, where the buttons, view switch and search field
stand, the list header with its columns and dividers, the disclosure
triangles, both scroll bars and the grow box. Colours are sampled at five
points down the window.

## Masked: not judged

Otorongo's own artwork and drawing, and text in the substitute font: the
title and its icon, the toolbar's pictures and labels, the view switch's
pictures, the status line, the icons and their names, and the list's small
pictures, names, dates, sizes and column titles. The status bar's small
pictures at its left (`filemanager-1`, `trashcan`) are masked and **not
drawn.**

The masks hide places, so these were placed by measuring the references and
checked by eye, not by the tool: the toolbar labels' middles (each within a
point of Jaguar's), the icon grid (filemanager-2's columns and rows), and
where the list's words start and end.

## Accepted

Each cites the record whose Deviations section has it: the three title bar
lights and the toolbar button, the round Back and Forward buttons
(`finder-toolbar`), the view switch's ends (`segmented`), the search field's
rim (`searchfield@filemanager-2`), and the scroll thumbs' caps with the
horizontal channel's far end (`scroller-v`, `scroller-h`).

## What the references changed

- The scroll thumb stops 6 points short of the channel's start
  (`NSScroller`; the two scroller scenes were refitted, unscrolled).
- The window is 428 high, and the icon view's last row ends 4 short, which
  gives `filemanager-2`'s thumb.
- The toolbar's item widths and left margin are `filemanager-2`'s, set on the
  Finder's own toolbar: the general rule is `menu-1`'s
  ([toolbar-appkit.md](toolbar-appkit.md)).
- The two labels Back and Forward grey together, only while neither button
  can be used.
- A folder's alias has no disclosure triangle, and the status line counts a
  list's rows, those in open folders too.

## Deviations (deliberate)

- no pictures at the status bar's left
- the computer's window shows only the startup disk in a real session (no
  Network place yet; the scene shows both, as the reference does)
- column view's segment is disabled (D13)
- how a selected icon looks, and a selected row, are in no reference
  (REFERENCE-SCREENS §5; recorded in `finder-composed.md` when the rest of
  the unreferenced screens are)
