# refcheck: sysprefs-mouse

- Verdict: **PASS with accepted deviations**
- Date: 2026-12-17
- Reference: `mouse`
- Render: git `edae69d+dirty`
- Theme: `/home/jkane/Projects/desktop/Otorongo/Packages/otorongo-appearance/Sources/Appearance/Themes/Aqua` (OTO_THEME_DIR)
- Size: 623×325
- Differing pixels: 0.11 %
- Bars: ΔE ≤ 2.0 fills, ≤ 3.0 gradients (OKLab ×100); geometry 0 px; regions ≥ 4 px over 48

## Accepted differences

Each lies inside a region the recipe accepts, citing the record whose deviations accept it.

- content: 24 px differ in 54,5,4,11 (extra or missing) — accepted: minimise light rim [gadget.minimize-active]
- content: 23 px differ in 45,5,4,11 (extra or missing) — accepted: minimise light rim [gadget.minimize-active]
- content: 18 px differ in 454,151,7,7 (extra or missing) — accepted: slider knob shadow and track end caps [slider-graduated@keyboard-1]
- content: 16 px differ in 460,140,3,12 (extra or missing) — accepted: slider knob shadow and track end caps [slider-graduated@keyboard-1]
- content: 14 px differ in 23,6,3,10 (extra or missing) — accepted: close light rim [gadget.close-active]
- content: 13 px differ in 33,6,3,10 (extra or missing) — accepted: close light rim [gadget.close-active]
- content: 9 px differ in 447,139,2,5 (extra or missing) — accepted: slider knob shadow and track end caps [slider-graduated@keyboard-1]
- content: 5 px differ in 49,17,5,1 (extra or missing) — accepted: minimise light rim [gadget.minimize-active]
- content: 5 px differ in 177,152,3,3 (extra or missing) — accepted: slider knob shadow and track end caps [slider-graduated@keyboard-1]
- content: 4 px differ in 167,139,2,3 (extra or missing) — accepted: slider knob shadow and track end caps [slider-graduated@keyboard-1]

## Regions that differ

- 54,5,4,11: 24 px
- 45,5,4,11: 23 px
- 454,151,7,7: 18 px
- 460,140,3,12: 16 px
- 23,6,3,10: 14 px
- 33,6,3,10: 13 px
- 447,139,2,5: 9 px
- 49,17,5,1: 5 px
- 177,152,3,3: 5 px
- 167,139,2,3: 4 px

## Deviations (deliberate)

- text and the toolbar's icons are masked (substitute font, Tango-derived icons); the window's close and minimise light rims are accepted as recorded; the slider knobs and track end caps as recorded in slider-graduated@keyboard-1; the test box's rim is drawn by the pane from measured pixels (no part record for this box); the reference shows no scrolling-speed control, so the pane has none
