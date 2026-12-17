# refcheck: sysprefs-datetime-1

- Verdict: **PASS with accepted deviations**
- Date: 2026-12-17
- Reference: `timedate-1`
- Render: git `66c6cf2+dirty`
- Theme: `/home/jkane/Projects/desktop/Otorongo/Packages/otorongo-appearance/Sources/Appearance/Themes/Aqua` (OTO_THEME_DIR)
- Size: 623×530
- Differing pixels: 0.06 %
- Bars: ΔE ≤ 2.0 fills, ≤ 3.0 gradients (OKLab ×100); geometry 0 px; regions ≥ 4 px over 48

## Accepted differences

Each lies inside a region the recipe accepts, citing the record whose deviations accept it.

- content: 24 px differ in 54,5,4,11 (extra or missing) — accepted: minimise light rim [gadget.minimize-active]
- content: 23 px differ in 45,5,4,11 (extra or missing) — accepted: minimise light rim [gadget.minimize-active]
- content: 14 px differ in 23,6,3,10 (extra or missing) — accepted: close light rim [gadget.close-active]
- content: 13 px differ in 33,6,3,10 (extra or missing) — accepted: close light rim [gadget.close-active]
- content: 5 px differ in 49,17,5,1 (extra or missing) — accepted: minimise light rim [gadget.minimize-active]

## Regions that differ

- 54,5,4,11: 24 px
- 45,5,4,11: 23 px
- 23,6,3,10: 14 px
- 33,6,3,10: 13 px
- 49,17,5,1: 5 px

## Deviations (deliberate)

- font: Noto Sans substitutes for Lucida Grande (every label, tab title, pop-up title and the window title masked); the toolbar icons are Tango-derived and masked; tab widths follow the substitute font, so the tab strip is masked (as appkit-tabview@power-1)
- masked: the analogue clock, the calendar grid and the month/year arrow buttons are Otorongo's own drawn views with no theme part (so no part check); the time text and padlock picture are masked
- the time field uses the square bezel (textfield.square), exposed as NSTextFieldCell.usesSquareBezel with a test
