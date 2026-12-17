# refcheck: sysprefs-intl-1

- Verdict: **PASS with accepted deviations**
- Date: 2026-12-17
- Reference: `international-1`
- Render: git `98daf6e+dirty`
- Theme: `/home/jkane/Projects/desktop/Otorongo/Packages/otorongo-appearance/Sources/Appearance/Themes/Aqua` (OTO_THEME_DIR)
- Size: 623×550
- Differing pixels: 0.12 %
- Bars: ΔE ≤ 2.0 fills, ≤ 3.0 gradients (OKLab ×100); geometry 0 px; regions ≥ 4 px over 48

## Accepted differences

Each lies inside a region the recipe accepts, citing the record whose deviations accept it.

- content: 74 px differ in 519,379,6,21 (extra or missing) — accepted: popup arrow cap [popup@appearance-1]
- content: 24 px differ in 54,5,4,11 (extra or missing) — accepted: minimise light rim [gadget.minimize-active]
- content: 23 px differ in 45,5,4,11 (extra or missing) — accepted: minimise light rim [gadget.minimize-active]
- content: 14 px differ in 23,6,3,10 (extra or missing) — accepted: close light rim [gadget.close-active]
- content: 14 px differ in 358,272,6,9 (extra or missing) — accepted: cap rim anti-aliasing (right cap) [button-regular@power-1]
- content: 13 px differ in 33,6,3,10 (extra or missing) — accepted: close light rim [gadget.close-active]
- content: 13 px differ in 264,161,4,5 (extra or missing) — accepted: thumb end caps and wave [scroller-v]
- content: 7 px differ in 264,191,3,4 (extra or missing) — accepted: thumb end caps and wave [scroller-v]
- content: 6 px differ in 370,382,2,3 (extra or missing) — accepted: popup left cap rim [popup@appearance-1]
- content: 6 px differ in 514,383,2,4 (extra or missing) — accepted: popup arrow cap [popup@appearance-1]
- content: 6 px differ in 514,391,2,4 (extra or missing) — accepted: popup arrow cap [popup@appearance-1]
- content: 5 px differ in 49,17,5,1 (extra or missing) — accepted: minimise light rim [gadget.minimize-active]
- content: 5 px differ in 355,271,3,2 (extra or missing) — accepted: cap rim anti-aliasing (right cap) [button-regular@power-1]
- content: 5 px differ in 502,379,2,3 (extra or missing) — accepted: popup arrow cap [popup@appearance-1]

## Regions that differ

- 519,379,6,21: 74 px
- 54,5,4,11: 24 px
- 45,5,4,11: 23 px
- 23,6,3,10: 14 px
- 358,272,6,9: 14 px
- 33,6,3,10: 13 px
- 264,161,4,5: 13 px
- 264,191,3,4: 7 px
- 370,382,2,3: 6 px
- 514,383,2,4: 6 px
- 514,391,2,4: 6 px
- 49,17,5,1: 5 px
- 355,271,3,2: 5 px
- 502,379,2,3: 5 px

## Deviations (deliberate)

- font: Noto Sans substitutes for Lucida Grande (every label, tab title, pop-up title and the window title masked); the toolbar icons are Tango-derived and masked; tab widths follow the substitute font, so the tab strip is masked (as appkit-tabview@power-1)
- the language and script lists hold stand-in rows (the script list's CJK names draw as boxes with the available fonts), so their text is masked; the list frames, scroll bars and the Edit button are compared. Fixed 2026-12-17: the language list was 1 px too tall, the Edit button 1 px left and the script list 1 px high, 13 px short and without its (dimmed) scroll bar; thumb ends, the Edit button caps and the Behaviors pop-up caps are accepted under scroller-v, button-regular@power-1 and popup@appearance-1
