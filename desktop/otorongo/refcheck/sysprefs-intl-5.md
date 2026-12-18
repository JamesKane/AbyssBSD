# refcheck: sysprefs-intl-5

- Verdict: **PASS with accepted deviations**
- Date: 2026-12-17
- Reference: `international-5`
- Render: git `37e7646+dirty`
- Theme: `/home/jkane/Projects/desktop/Otorongo/Packages/otorongo-appearance/Sources/Appearance/Themes/Aqua` (OTO_THEME_DIR)
- Size: 623×550
- Differing pixels: 0.11 %
- Bars: ΔE ≤ 2.0 fills, ≤ 3.0 gradients (OKLab ×100); geometry 0 px; regions ≥ 4 px over 48

## Accepted differences

Each lies inside a region the recipe accepts, citing the record whose deviations accept it.

- content: 39 px differ in 488,245,13,7 (extra or missing) — accepted: thumb end caps and wave [scroller-v]
- content: 24 px differ in 54,5,4,11 (extra or missing) — accepted: minimise light rim [gadget.minimize-active]
- content: 23 px differ in 45,5,4,11 (extra or missing) — accepted: minimise light rim [gadget.minimize-active]
- content: 14 px differ in 23,6,3,10 (extra or missing) — accepted: close light rim [gadget.close-active]
- content: 14 px differ in 428,467,2,8 (extra or missing) — accepted: cap rim anti-aliasing (left cap) [button-regular@power-1]
- content: 13 px differ in 33,6,3,10 (extra or missing) — accepted: close light rim [gadget.close-active]
- content: 13 px differ in 489,214,4,5 (extra or missing) — accepted: thumb end caps and wave [scroller-v]
- content: 13 px differ in 497,462,6,8 (extra or missing) — accepted: cap rim anti-aliasing (right cap) [button-regular@power-1]
- content: 5 px differ in 49,17,5,1 (extra or missing) — accepted: minimise light rim [gadget.minimize-active]
- content: 5 px differ in 494,461,3,2 (extra or missing) — accepted: cap rim anti-aliasing (right cap) [button-regular@power-1]

## Regions that differ

- 488,245,13,7: 39 px
- 54,5,4,11: 24 px
- 45,5,4,11: 23 px
- 23,6,3,10: 14 px
- 428,467,2,8: 14 px
- 33,6,3,10: 13 px
- 489,214,4,5: 13 px
- 497,462,6,8: 13 px
- 49,17,5,1: 5 px
- 494,461,3,2: 5 px

## Deviations (deliberate)

- font: Noto Sans substitutes for Lucida Grande (every label, tab title, pop-up title, header title and the window title masked); the toolbar icons are Tango-derived and masked; tab widths follow the substitute font, so the tab strip is masked (as appkit-tabview@power-1)
- flags: the small flags are drawn from their public geometry (rectangles and bands, InputFlags.swift), not the reference's pixels, and the Character Palette icon is not drawn; the 13 by 20 icon cell of each visible row is masked. Rows after the 12th are stand-ins (67 layouts so that the scroll thumb's length matches)
- the U.S. box (disabled and checked) now matches: the checkbox part repaints a disabled box in the plain look (controls.dl), fixed 2026-12-17
