# refcheck: sysprefs-keyboard-2

- Verdict: **PASS with accepted deviations**
- Date: 2026-12-17
- Reference: `keyboard-2`
- Render: git `edae69d+dirty`
- Theme: `/home/jkane/Projects/desktop/Otorongo/Packages/otorongo-appearance/Sources/Appearance/Themes/Aqua` (OTO_THEME_DIR)
- Size: 623×568
- Differing pixels: 0.20 %
- Bars: ΔE ≤ 2.0 fills, ≤ 3.0 gradients (OKLab ×100); geometry 0 px; regions ≥ 4 px over 48

## Accepted differences

Each lies inside a region the recipe accepts, citing the record whose deviations accept it.

- content: 164 px differ in 268,91,11,24 (extra or missing) — accepted: tab strip: widths follow the substitute font's labels [tabs]
- content: 95 px differ in 197,91,8,23 (extra or missing) — accepted: tab strip: widths follow the substitute font's labels [tabs]
- content: 77 px differ in 423,91,5,24 (extra or missing) — accepted: tab strip: widths follow the substitute font's labels [tabs]
- content: 33 px differ in 327,453,14,6 (extra or missing) — accepted: radio rim antialiasing [radio-on@appearance-1]
- content: 24 px differ in 54,5,4,11 (extra or missing) — accepted: minimise light rim [gadget.minimize-active]
- content: 23 px differ in 45,5,4,11 (extra or missing) — accepted: minimise light rim [gadget.minimize-active]
- content: 20 px differ in 330,465,9,4 (extra or missing) — accepted: radio rim antialiasing [radio-on@appearance-1]
- content: 14 px differ in 23,6,3,10 (extra or missing) — accepted: close light rim [gadget.close-active]
- content: 13 px differ in 33,6,3,10 (extra or missing) — accepted: close light rim [gadget.close-active]
- content: 9 px differ in 332,457,4,3 (extra or missing) — accepted: radio rim antialiasing [radio-on@appearance-1]
- content: 6 px differ in 332,461,4,2 (extra or missing) — accepted: radio rim antialiasing [radio-on@appearance-1]
- content: 5 px differ in 49,17,5,1 (extra or missing) — accepted: minimise light rim [gadget.minimize-active]
- content: 5 px differ in 254,187,2,4 (extra or missing) — accepted: popup left cap rim [appkit-popup@appearance-1]
- content: 4 px differ in 340,461,1,4 (extra or missing) — accepted: radio rim antialiasing [radio-on@appearance-1]

## Regions that differ

- 268,91,11,24: 164 px
- 197,91,8,23: 95 px
- 423,91,5,24: 77 px
- 327,453,14,6: 33 px
- 54,5,4,11: 24 px
- 45,5,4,11: 23 px
- 330,465,9,4: 20 px
- 23,6,3,10: 14 px
- 33,6,3,10: 13 px
- 332,457,4,3: 9 px
- 332,461,4,2: 6 px
- 49,17,5,1: 5 px
- 254,187,2,4: 5 px
- 340,461,1,4: 4 px

## Deviations (deliberate)

- text and the toolbar's icons are masked (substitute font, Tango-derived icons); the window's close and minimise light rims are accepted as recorded; tab widths follow the substitute font's labels (tabs); radio and pop-up rims as recorded for radio-on/off@appearance-1 and popup@appearance-1; the pop-up lists only Function keys (the reference shows no other choice)
