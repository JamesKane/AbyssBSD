# refcheck: sysprefs-screeneffects-2

- Verdict: **PASS with accepted deviations**
- Date: 2026-12-17
- Reference: `screensaver-2`
- Render: git `edae69d+dirty`
- Theme: `/home/jkane/Projects/desktop/Otorongo/Packages/otorongo-appearance/Sources/Appearance/Themes/Aqua` (OTO_THEME_DIR)
- Size: 623×450
- Differing pixels: 0.07 %
- Bars: ΔE ≤ 2.0 fills, ≤ 3.0 gradients (OKLab ×100); geometry 0 px; regions ≥ 4 px over 48

## Accepted differences

Each lies inside a region the recipe accepts, citing the record whose deviations accept it.

- content: 24 px differ in 54,5,4,11 (extra or missing) — accepted: minimise light rim [gadget.minimize-active]
- content: 23 px differ in 45,5,4,11 (extra or missing) — accepted: minimise light rim [gadget.minimize-active]
- content: 14 px differ in 23,6,3,10 (extra or missing) — accepted: close light rim [gadget.close-active]
- content: 13 px differ in 33,6,3,10 (extra or missing) — accepted: close light rim [gadget.close-active]
- content: 7 px differ in 135,170,4,2 (extra or missing) — accepted: slider track end cap highlight [slider@power-1]
- content: 5 px differ in 49,17,5,1 (extra or missing) — accepted: minimise light rim [gadget.minimize-active]
- content: 5 px differ in 225,178,3,3 (extra or missing) — accepted: slider knob tip apex [slider@power-1]
- content: 4 px differ in 215,165,2,3 (extra or missing) — accepted: slider knob shadow [slider@power-1]

## Regions that differ

- 54,5,4,11: 24 px
- 45,5,4,11: 23 px
- 23,6,3,10: 14 px
- 33,6,3,10: 13 px
- 135,170,4,2: 7 px
- 49,17,5,1: 5 px
- 225,178,3,3: 5 px
- 215,165,2,3: 4 px

## Deviations (deliberate)

- Labels, tick captions, radio titles and the tab labels (tab strip) are masked (substitute font; tab widths follow the label's width). The slider is the theme's, graduated from its start, with 13 ticks: the part's by-count ticks were raised from 12 to 13 for it (each tick floored to a pixel, as Jaguar places them); the end-cap, knob-tip and knob-shadow differences are those recorded in slider@power-1.
