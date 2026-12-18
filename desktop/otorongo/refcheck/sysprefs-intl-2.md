# refcheck: sysprefs-intl-2

- Verdict: **PASS with accepted deviations**
- Date: 2026-12-17
- Reference: `international-2`
- Render: git `66c6cf2+dirty`
- Theme: `/home/jkane/Projects/desktop/Otorongo/Packages/otorongo-appearance/Sources/Appearance/Themes/Aqua` (OTO_THEME_DIR)
- Size: 623×550
- Differing pixels: 0.21 %
- Bars: ΔE ≤ 2.0 fills, ≤ 3.0 gradients (OKLab ×100); geometry 0 px; regions ≥ 4 px over 48

## Accepted differences

Each lies inside a region the recipe accepts, citing the record whose deviations accept it.

- content: 38 px differ in 227,234,5,20 (extra or missing) — accepted: popup arrow cap and left cap rim [popup@appearance-1]
- content: 38 px differ in 227,267,5,20 (extra or missing) — accepted: popup arrow cap and left cap rim [popup@appearance-1]
- content: 38 px differ in 227,333,5,20 (extra or missing) — accepted: popup arrow cap and left cap rim [popup@appearance-1]
- content: 34 px differ in 227,300,5,18 (extra or missing) — accepted: popup arrow cap and left cap rim [popup@appearance-1]
- content: 33 px differ in 210,234,2,20 (extra or missing) — accepted: popup arrow cap and left cap rim [popup@appearance-1]
- content: 33 px differ in 210,267,2,20 (extra or missing) — accepted: popup arrow cap and left cap rim [popup@appearance-1]
- content: 33 px differ in 210,300,2,20 (extra or missing) — accepted: popup arrow cap and left cap rim [popup@appearance-1]
- content: 33 px differ in 210,333,2,20 (extra or missing) — accepted: popup arrow cap and left cap rim [popup@appearance-1]
- content: 24 px differ in 54,5,4,11 (extra or missing) — accepted: minimise light rim [gadget.minimize-active]
- content: 23 px differ in 45,5,4,11 (extra or missing) — accepted: minimise light rim [gadget.minimize-active]
- content: 14 px differ in 23,6,3,10 (extra or missing) — accepted: close light rim [gadget.close-active]
- content: 13 px differ in 33,6,3,10 (extra or missing) — accepted: close light rim [gadget.close-active]
- content: 13 px differ in 217,246,6,4 (extra or missing) — accepted: popup arrow cap and left cap rim [popup@appearance-1]
- content: 13 px differ in 217,279,6,4 (extra or missing) — accepted: popup arrow cap and left cap rim [popup@appearance-1]
- content: 13 px differ in 217,312,6,4 (extra or missing) — accepted: popup arrow cap and left cap rim [popup@appearance-1]
- content: 13 px differ in 217,345,6,4 (extra or missing) — accepted: popup arrow cap and left cap rim [popup@appearance-1]
- content: 12 px differ in 217,238,6,4 (extra or missing) — accepted: popup arrow cap and left cap rim [popup@appearance-1]
- content: 12 px differ in 217,271,6,4 (extra or missing) — accepted: popup arrow cap and left cap rim [popup@appearance-1]
- content: 12 px differ in 217,304,6,4 (extra or missing) — accepted: popup arrow cap and left cap rim [popup@appearance-1]
- content: 12 px differ in 217,337,6,4 (extra or missing) — accepted: popup arrow cap and left cap rim [popup@appearance-1]
- content: 7 px differ in 250,140,3,5 (extra or missing) — accepted: popup left cap rim [popup@appearance-1]
- content: 6 px differ in 341,205,3,4 (extra or missing) — accepted: popup left cap rim [popup@appearance-1]
- content: 5 px differ in 49,17,5,1 (extra or missing) — accepted: minimise light rim [gadget.minimize-active]
- content: 5 px differ in 250,156,3,3 (extra or missing) — accepted: popup left cap rim [popup@appearance-1]

## Regions that differ

- 227,234,5,20: 38 px
- 227,267,5,20: 38 px
- 227,333,5,20: 38 px
- 227,300,5,18: 34 px
- 210,234,2,20: 33 px
- 210,267,2,20: 33 px
- 210,300,2,20: 33 px
- 210,333,2,20: 33 px
- 54,5,4,11: 24 px
- 45,5,4,11: 23 px
- 23,6,3,10: 14 px
- 33,6,3,10: 13 px
- 217,246,6,4: 13 px
- 217,279,6,4: 13 px
- 217,312,6,4: 13 px
- 217,345,6,4: 13 px
- 217,238,6,4: 12 px
- 217,271,6,4: 12 px
- 217,304,6,4: 12 px
- 217,337,6,4: 12 px
- 250,140,3,5: 7 px
- 341,205,3,4: 6 px
- 49,17,5,1: 5 px
- 250,156,3,3: 5 px

## Deviations (deliberate)

- font: Noto Sans substitutes for Lucida Grande (every label, tab title, pop-up title and the window title masked); the toolbar icons are Tango-derived and masked; tab widths follow the substitute font, so the tab strip is masked (as appkit-tabview@power-1)
- the Weekday/Month/Day/Year pop-ups' arrow caps are accepted under popup@appearance-1; the sample box is a drawn view (fill and border measured from the reference)
