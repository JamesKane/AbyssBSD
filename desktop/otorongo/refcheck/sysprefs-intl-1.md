# refcheck: sysprefs-intl-1

- Verdict: **FAIL**
- Date: 2026-12-17
- Reference: `international-1`
- Render: git `66c6cf2+dirty`
- Theme: `/home/jkane/Projects/desktop/Otorongo/Packages/otorongo-appearance/Sources/Appearance/Themes/Aqua` (OTO_THEME_DIR)
- Size: 623×550
- Differing pixels: 0.19 %
- Bars: ΔE ≤ 2.0 fills, ≤ 3.0 gradients (OKLab ×100); geometry 0 px; regions ≥ 4 px over 48

## Failures

- content: 20 px differ in 264,275,10,2 (extra or missing)
- content: 9 px differ in 266,269,7,2 (extra or missing)
- content: 9 px differ in 266,281,7,2 (extra or missing)
- content: 8 px differ in 296,273,4,4 (extra or missing)
- content: 5 px differ in 354,290,3,2 (extra or missing)
- content: 5 px differ in 264,291,5,1 (extra or missing)
- content: 4 px differ in 268,260,4,1 (extra or missing)
- content: 4 px differ in 108,341,2,2 (extra or missing)

## Accepted differences

Each lies inside a region the recipe accepts, citing the record whose deviations accept it.

- content: 74 px differ in 519,379,6,21 (extra or missing) — accepted: popup arrow cap [popup@appearance-1]
- content: 36 px differ in 354,271,11,17 (extra or missing) — accepted: cap rim anti-aliasing (right cap) [button-regular@power-1]
- content: 24 px differ in 54,5,4,11 (extra or missing) — accepted: minimise light rim [gadget.minimize-active]
- content: 23 px differ in 45,5,4,11 (extra or missing) — accepted: minimise light rim [gadget.minimize-active]
- content: 22 px differ in 266,192,10,6 (extra or missing) — accepted: thumb end caps and wave [scroller-v]
- content: 14 px differ in 23,6,3,10 (extra or missing) — accepted: close light rim [gadget.close-active]
- content: 13 px differ in 33,6,3,10 (extra or missing) — accepted: close light rim [gadget.close-active]
- content: 13 px differ in 264,161,4,5 (extra or missing) — accepted: thumb end caps and wave [scroller-v]
- content: 10 px differ in 264,191,4,4 (extra or missing) — accepted: thumb end caps and wave [scroller-v]
- content: 6 px differ in 370,382,2,3 (extra or missing) — accepted: popup left cap rim [popup@appearance-1]
- content: 6 px differ in 514,383,2,4 (extra or missing) — accepted: popup arrow cap [popup@appearance-1]
- content: 6 px differ in 514,391,2,4 (extra or missing) — accepted: popup arrow cap [popup@appearance-1]
- content: 5 px differ in 49,17,5,1 (extra or missing) — accepted: minimise light rim [gadget.minimize-active]
- content: 5 px differ in 502,379,2,3 (extra or missing) — accepted: popup arrow cap [popup@appearance-1]

## Regions that differ

- 519,379,6,21: 74 px
- 354,271,11,17: 36 px
- 54,5,4,11: 24 px
- 45,5,4,11: 23 px
- 266,192,10,6: 22 px
- 264,275,10,2: 20 px
- 23,6,3,10: 14 px
- 33,6,3,10: 13 px
- 264,161,4,5: 13 px
- 264,191,4,4: 10 px
- 266,269,7,2: 9 px
- 266,281,7,2: 9 px
- 296,273,4,4: 8 px
- 370,382,2,3: 6 px
- 514,383,2,4: 6 px
- 514,391,2,4: 6 px
- 49,17,5,1: 5 px
- 354,290,3,2: 5 px
- 264,291,5,1: 5 px
- 502,379,2,3: 5 px
- 268,260,4,1: 4 px
- 108,341,2,2: 4 px

## Deviations (deliberate)

- font: Noto Sans substitutes for Lucida Grande (every label, tab title, pop-up title and the window title masked); the toolbar icons are Tango-derived and masked; tab widths follow the substitute font, so the tab strip is masked (as appkit-tabview@power-1)
- FAIL, not accepted: the scroll bar's arrow glyph rows (about 50 px) differ by a sub-pixel position; thumb ends, the Edit button caps and the Behaviors pop-up caps are accepted under scroller-v, button-regular@power-1 and popup@appearance-1; the language list holds 16 languages so that the thumb's length matches
