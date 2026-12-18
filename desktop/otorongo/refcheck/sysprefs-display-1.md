# refcheck: sysprefs-display-1

- Verdict: **PASS with accepted deviations**
- Date: 2026-12-17
- Reference: `display-1`
- Render: git `edae69d+dirty`
- Theme: `/home/jkane/Projects/desktop/Otorongo/Packages/otorongo-appearance/Sources/Appearance/Themes/Aqua` (OTO_THEME_DIR)
- Size: 623×434
- Differing pixels: 0.13 %
- Bars: ΔE ≤ 2.0 fills, ≤ 3.0 gradients (OKLab ×100); geometry 0 px; regions ≥ 4 px over 48

## Accepted differences

Each lies inside a region the recipe accepts, citing the record whose deviations accept it.

- content: 94 px differ in 314,94,8,24 (extra or missing) — accepted: tab strip: widths follow the substitute font's labels [tabs]
- content: 78 px differ in 247,94,5,24 (extra or missing) — accepted: tab strip: widths follow the substitute font's labels [tabs]
- content: 24 px differ in 54,5,4,11 (extra or missing) — accepted: minimise light rim [gadget.minimize-active]
- content: 23 px differ in 45,5,4,11 (extra or missing) — accepted: minimise light rim [gadget.minimize-active]
- content: 14 px differ in 23,6,3,10 (extra or missing) — accepted: close light rim [gadget.close-active]
- content: 13 px differ in 33,6,3,10 (extra or missing) — accepted: close light rim [gadget.close-active]
- content: 5 px differ in 49,17,5,1 (extra or missing) — accepted: minimise light rim [gadget.minimize-active]

## Regions that differ

- 314,94,8,24: 94 px
- 247,94,5,24: 78 px
- 54,5,4,11: 24 px
- 45,5,4,11: 23 px
- 23,6,3,10: 14 px
- 33,6,3,10: 13 px
- 49,17,5,1: 5 px

## Deviations (deliberate)

- text and the toolbar's icons are masked (substitute font, Tango-derived icons); the window's close and minimise light rims are accepted as recorded; tab widths follow the substitute font's labels (tabs); the resolution shows the screen's own size and the refresh rate is 60 Hz, not the reference's 1024 x 768 and 85 Hertz (text, masked); the list's scroller is drawn disabled by the part
