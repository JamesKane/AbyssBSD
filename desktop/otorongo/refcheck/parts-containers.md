# Parts: containers and Finder (PHASE1 P1.13/P1.19, group G3)

Owner files: `Themes/Aqua/parts/containers.dl`, `parts/finder.dl` (in
`Packages/otorongo-appearance/Sources/Appearance/`). Region recipes for these
checks are in [regions/containers/](regions/containers/); each draws the parts
over the reference and compares the whole image. Goldens:
`Packages/otorongo-appearance/Tests/AppearanceTests/Goldens/containers.plist`
(39 renders). Sizes: regular only (Jaguar's small scroller and small tabs are
not in the gallery set).

Status: **pass** = the check passes; **deviations** = recorded with the
remaining differences listed in the record; **unverified** = no gallery
reference (REFERENCE-SCREENS §5).

| Part | States / params | Reference (region) | Status | Record |
|---|---|---|---|---|
| `scrolltrack` | — | filemanager-2 x614-628 y99-380; end ramps font-1 x116-130 y49-152 | deviations (with the thumb); end ramps fixed in F3 | [scroller-v.md](scroller-v.md), [font-1.md](font-1.md) |
| `scrolltrack.h` | — | openfile x41-389 y263-277 | deviations | [scroller-h.md](scroller-h.md) |
| `scrolltrack.disabled` | — | display-1 x248-262; filemanager-7 x204-218 | pass | [list.md](list.md), [browser.md](browser.md) |
| `scrollthumb` | — | filemanager-2 x614-628 y105-251 | deviations (end caps, wave) | [scroller-v.md](scroller-v.md) |
| `scrollthumb.h` | — | openfile x255-389 | deviations (end caps, wave) | [scroller-h.md](scroller-h.md) |
| `scrollarrow.up` / `.down` | `active` = the end box, `disabled` | filemanager-2 y381-412 | pass within scroller-v (glyph and boxes) | [scroller-v.md](scroller-v.md) |
| `scrollarrow.left` / `.right` | as above | openfile x390-421 | pass within scroller-h | [scroller-h.md](scroller-h.md) |
| `progress` | `$fill` (px) | copying-1 (empty), copying-2 (partial) x277-679 y255-273 | pass (over white; emulator reference) | [progress-empty.md](progress-empty.md), [progress-partial.md](progress-partial.md) |
| `progress.indeterminate` | `$phase` | none (no barber pole in the gallery) | unverified; composed from `progress`'s verified fill | — |
| `segmented.frame` / `.segment` / `.divider` | `selected`; `$x $w $first $last` | filemanager-2 x128-197 y34-56 | deviations (right end, a corner) | [segmented.md](segmented.md) |
| `segmented.label` | `selected`, `$label` | — (masked: toolbar glyphs, substitute font) | unverified text | — |
| `segmented.gloss` | — | — | **removed**: the gloss is part of the measured profiles | — |
| `tabpane` | — | power-1 x29-595 y115-390; timedate-1, display-1, keyboard-1 | pass in the whole-screen checks (F3); 1-7 levels at the bottom corners; keyboard-1's lighter bottom line is a reference disagreement (3 against 1) | [tabs.md](tabs.md), [power-1.md](power-1.md) |
| `tab` | `selected`, `$label` | power-1 x247-375 y92-114; timedate-1 x98-520; display-1 | junctions and corners sampled from the references (F3); pass in the whole-screen checks | [tabs.md](tabs.md) |
| `tab.merge` | `$pane` | power-1 y115-116 | deviations (ΔE 3.2 at the right end) | [tabs.md](tabs.md) |
| `listheader` | `selected` (sorted), `$label` | tasks-1 y71-87; filemanager-3 y99-115 | pass | [listheader.md](listheader.md), [listheader-sorted.md](listheader-sorted.md) |
| `listheader.divider` | — | tasks-1 x177; filemanager-3 x524 | pass | as above |
| `listheader.corner` | — | tasks-1 x503-518 | pass (glyph masked) | [listheader.md](listheader.md) |
| `listview` | — | display-1 | pass | [list.md](list.md) |
| `listview.frame` | — | display-1 x68-263 y174-357 | pass | [list.md](list.md) |
| `listview.frame.openright` | — | font-1 x259-304 y73-185 (the sizes list, open on the right) | pass in font-1 (F3) | [font-1.md](font-1.md) |
| `listview.selection` | `focused` | display-1 (unfocused grey) | pass unfocused; `focused` blue unverified | [list.md](list.md) |
| `listview.stripe` | — | none (Jaguar's standard lists have no stripes) | unverified | — |
| `browser.selection` | `focused` | filemanager-7 (both), filemanager-5, openfile | pass | [browser.md](browser.md) |
| `browser.arrow` | `selected`, `focused` (on a blue selection) | filemanager-7 x193-199; openfile x211-217 y101-109 | pass; `focused` tint #8fa2bc/#647183 (F3); shape deviation (9 vs 7 rows) recorded in browser.md | [browser.md](browser.md), [openfile.md](openfile.md) |
| `browser.grip` | — | filemanager-7 x210/213 y402-408 | pass | [browser.md](browser.md) |
| `groupbox` | `$label` | none (no titled box in the set) | unverified | — |
| `iconlabel.selected` | — | none | unverified | — |
| `finder.toolbar` | — | filemanager-2 y23-78 | pass within finder-toolbar | [finder-toolbar.md](finder-toolbar.md) |
| `finder.toolbar.separator` | — | filemanager-2 x213 y26-74 | pass within finder-toolbar | [finder-toolbar.md](finder-toolbar.md) |
| `finder.status` | `$label` | filemanager-2 y79-98 | pass (text masked) | [finder-toolbar.md](finder-toolbar.md) |
| `finder.back` / `finder.forward` | `disabled`, `pressed` | filemanager-2 x30-52, x79-101 y31-54 | deviations (ring softness, glyph AA) | [finder-toolbar.md](finder-toolbar.md) |
| `finder.viewswitch` | `selected` | glyph artwork (Otorongo's own drawing) | not compared (artwork) | — |
| `finder.header` / `.header.divider` | as listheader | = `listheader` | pass (same lists) | [listheader-sorted.md](listheader-sorted.md) |
| `finder.welledge` | — | filemanager-2 #a3a3a3 lines | pass (same line as finder.toolbar's) | — |
| `finder.selection`, `finder.namefield`, `finder.namefield.caret` | — | none | unverified | — |

Counts: 38 lists. Checks recorded: 11 (6 pass, 5 with recorded deviations).
Verified (pass or deviations): 28 lists. Unverified for want of a
reference: 9 (`progress.indeterminate`, `listview.stripe`, `groupbox`,
`iconlabel.selected`, `finder.selection`, `finder.namefield`,
`finder.namefield.caret`, `segmented.label` text, `listview.selection`'s
focused blue). Not compared: `finder.viewswitch` (artwork).

## Outline and table header parts (PHASE4 S5.3)

In `parts/outline.dl`, drawn pixel by pixel from the pixels measured, so the
checks of the reference each was measured from hold by construction; the open
triangle's check against filemanager-4 is the independent one. No golden is
frozen yet. Their checks are scene recipes in [scenes/](scenes/) (those that
share the records' names), not region recipes, and the counts above don't
include these two lists.

| Part | States / params | Reference (region) | Status | Record |
|---|---|---|---|---|
| `outline.disclosure` | `on` (open) | filemanager-3 x24-32 y158-168; filemanager-4 x23-33 y160-168 | pass | [outline-disclosure@filemanager-3.md](outline-disclosure@filemanager-3.md), [outline-disclosure-open@filemanager-4.md](outline-disclosure-open@filemanager-4.md) |
| `listheader.sortindicator` | `on` (descending) | filemanager-3 x331-339 y102-108 | pass ascending; descending unverified (no reference) | [listheader-sortindicator@filemanager-3.md](listheader-sortindicator@filemanager-3.md) |

## Fix round F3 (2026-11-28)

Defects found by the whole-screen checks (scenes-S1.md, scenes-S2.md) and what
was done:

- **`tabpane`**: the band runs only between the edge lines (x+5..x+w-7), with
  darker end columns; the edge columns are left open through the band rows so
  the window shows through the faint edge line; the bottom line fades into each
  corner over six pixels; a steeper bottom shadow is added. The "1 px inside"
  and "1 px high" findings were a recipe convention mismatch, not a drawing
  error: the part's rect puts the edge lines at x+4 and x+w-6 and the bottom
  line at y+h-5 (power-1's measurement). timedate-1, display-1 and keyboard-1's
  recipes had measured the pane one column narrower and two rows shorter; their
  `tabpane` rects are corrected to the convention.
- **`tab`**: edge columns sampled from the references (below the 3 px corner),
  the selected tab's left shadow column, and pixel-exact top corners (the
  corner is not a plain arc in Jaguar).
- **`scrolltrack`**: measured end ramps (dark rim, 13-row shading) at both ends;
  the top cap 1 px higher.
- **`listview.frame.openright`**: new.
- **`browser.arrow`**: a `focused` tint.

Recipe edits: `tabpane` rects in scenes/timedate-1, display-1, keyboard-1;
font-1's sizes-list frame → `listview.frame.openright`; openfile's selected-row
arrow gets `selected, focused`.
