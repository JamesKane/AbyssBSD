# refcheck: sysprefs-keyboard-1

- Verdict: **PASS with accepted deviations**
- Date: 2026-12-17
- Reference: `keyboard-1`
- Render: git `edae69d+dirty`
- Theme: `/home/jkane/Projects/desktop/Otorongo/Packages/otorongo-appearance/Sources/Appearance/Themes/Aqua` (OTO_THEME_DIR)
- Size: 623×568
- Differing pixels: 0.18 %
- Bars: ΔE ≤ 2.0 fills, ≤ 3.0 gradients (OKLab ×100); geometry 0 px; regions ≥ 4 px over 48

## Accepted differences

Each lies inside a region the recipe accepts, citing the record whose deviations accept it.

- content: 192 px differ in 267,91,12,24 (extra or missing) — accepted: tab strip: widths follow the substitute font's labels [tabs]
- content: 136 px differ in 197,91,8,24 (extra or missing) — accepted: tab strip: widths follow the substitute font's labels [tabs]
- content: 36 px differ in 425,92,3,22 (extra or missing) — accepted: tab strip: widths follow the substitute font's labels [tabs]
- content: 24 px differ in 54,5,4,11 (extra or missing) — accepted: minimise light rim [gadget.minimize-active]
- content: 23 px differ in 45,5,4,11 (extra or missing) — accepted: minimise light rim [gadget.minimize-active]
- content: 21 px differ in 235,191,7,7 (extra or missing) — accepted: slider knob shadow and track end caps [slider-graduated@keyboard-1]
- content: 18 px differ in 241,180,3,12 (extra or missing) — accepted: slider knob shadow and track end caps [slider-graduated@keyboard-1]
- content: 14 px differ in 23,6,3,10 (extra or missing) — accepted: close light rim [gadget.close-active]
- content: 14 px differ in 228,178,4,6 (extra or missing) — accepted: slider knob shadow and track end caps [slider-graduated@keyboard-1]
- content: 13 px differ in 33,6,3,10 (extra or missing) — accepted: close light rim [gadget.close-active]
- content: 8 px differ in 454,193,4,4 (extra or missing) — accepted: slider knob shadow and track end caps [slider-graduated@keyboard-1]
- content: 5 px differ in 49,17,5,1 (extra or missing) — accepted: minimise light rim [gadget.minimize-active]
- content: 4 px differ in 446,179,2,3 (extra or missing) — accepted: slider knob shadow and track end caps [slider-graduated@keyboard-1]
- content: 4 px differ in 459,189,3,2 (extra or missing) — accepted: slider knob shadow and track end caps [slider-graduated@keyboard-1]

## Regions that differ

- 267,91,12,24: 192 px
- 197,91,8,24: 136 px
- 425,92,3,22: 36 px
- 54,5,4,11: 24 px
- 45,5,4,11: 23 px
- 235,191,7,7: 21 px
- 241,180,3,12: 18 px
- 23,6,3,10: 14 px
- 228,178,4,6: 14 px
- 33,6,3,10: 13 px
- 454,193,4,4: 8 px
- 49,17,5,1: 5 px
- 446,179,2,3: 4 px
- 459,189,3,2: 4 px

## Deviations (deliberate)

- text and the toolbar's icons are masked (substitute font, Tango-derived icons); the window's close and minimise light rims are accepted as recorded; tab widths follow the substitute font's labels (tabs); the slider knobs and track end caps as recorded in slider-graduated@keyboard-1; the track is lightened through NSSlider.limitValue placed below the minimum (an AppKit workaround, no API for a graduated track); the field's selection edge follows the substitute font's text width (masked)
