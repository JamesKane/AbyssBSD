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
| `scrolltrack` | — | filemanager-2 x614-628 y99-380 | deviations (with the thumb) | [scroller-v.md](scroller-v.md) |
| `scrolltrack.h` | — | openfile x41-389 y263-277 | deviations | [scroller-h.md](scroller-h.md) |
| `scrolltrack.disabled` | — | display-1 x248-262; filemanager-7 x204-218 | pass | [list.md](list.md), [browser.md](browser.md) |
| `scrollthumb` | — | filemanager-2 x614-628 y105-251 | deviations (end caps, wave) | [scroller-v.md](scroller-v.md) |
| `scrollthumb.h` | — | openfile x255-389 | deviations (end caps) | [scroller-h.md](scroller-h.md) |
| `scrollarrow.up` / `.down` | `active` = the end box, `disabled` | filemanager-2 y381-412 | pass within scroller-v (glyph and boxes) | [scroller-v.md](scroller-v.md) |
| `scrollarrow.left` / `.right` | as above | openfile x390-421 | pass within scroller-h | [scroller-h.md](scroller-h.md) |
| `progress` | `$fill` (px) | copying-1 (empty), copying-2 (partial) x277-679 y255-273 | pass (over white; emulator reference) | [progress-empty.md](progress-empty.md), [progress-partial.md](progress-partial.md) |
| `progress.indeterminate` | `$phase` | none (no barber pole in the gallery) | unverified; composed from `progress`'s verified fill | — |
| `segmented.frame` / `.segment` / `.divider` | `selected`; `$x $w $first $last` | filemanager-2 x128-197 y34-56 | deviations (right end, a corner) | [segmented.md](segmented.md) |
| `segmented.label` | `selected`, `$label` | — (masked: toolbar glyphs, substitute font) | unverified text | — |
| `segmented.gloss` | — | — | **removed**: the gloss is part of the measured profiles | — |
| `tabpane` | — | power-1 x29-595 y115-390 | deviations (rim shadow 1 px strong) | [tabs.md](tabs.md) |
| `tab` | `selected`, `$label` | power-1 x247-375 y92-114 | deviations (tab junction, corners) | [tabs.md](tabs.md) |
| `tab.merge` | `$pane` | power-1 y115-116 | deviations (ΔE 3.2 at the right end) | [tabs.md](tabs.md) |
| `listheader` | `selected` (sorted), `$label` | tasks-1 y71-87; filemanager-3 y99-115 | pass | [listheader.md](listheader.md), [listheader-sorted.md](listheader-sorted.md) |
| `listheader.divider` | — | tasks-1 x177; filemanager-3 x524 | pass | as above |
| `listheader.corner` | — | tasks-1 x503-518 | pass (glyph masked) | [listheader.md](listheader.md) |
| `listview` | — | display-1 | pass | [list.md](list.md) |
| `listview.frame` | — | display-1 x68-263 y174-357 | pass | [list.md](list.md) |
| `listview.selection` | `focused` | display-1 (unfocused grey) | pass unfocused; `focused` blue unverified | [list.md](list.md) |
| `listview.stripe` | — | none (Jaguar's standard lists have no stripes) | unverified | — |
| `browser.selection` | `focused` | filemanager-7 (both), filemanager-5, openfile | pass | [browser.md](browser.md) |
| `browser.arrow` | `selected` | filemanager-7 x193-199 | pass | [browser.md](browser.md) |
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
