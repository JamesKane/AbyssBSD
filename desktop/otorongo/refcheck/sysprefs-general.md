# refcheck: sysprefs-general

- Verdict: **PASS with accepted deviations**
- Date: 2026-12-17
- Reference: `appearance-1`
- Render: git `87aecdc+dirty`
- Theme: `/home/jkane/Projects/desktop/Otorongo/Packages/otorongo-appearance/Sources/Appearance/Themes/Aqua` (OTO_THEME_DIR)
- Size: 623×504
- Differing pixels: 0.71 %
- Bars: ΔE ≤ 2.0 fills, ≤ 3.0 gradients (OKLab ×100); geometry 0 px; regions ≥ 4 px over 48

## Accepted differences

Each lies inside a region the recipe accepts, citing the record whose deviations accept it.

- content: 230 px differ in 325,334,14,21 (extra or missing) — accepted: popup arrow cap [popup@appearance-1]
- content: 230 px differ in 325,362,14,21 (extra or missing) — accepted: popup arrow cap [popup@appearance-1]
- content: 218 px differ in 367,443,13,21 (extra or missing) — accepted: popup arrow cap [popup@appearance-1]
- content: 214 px differ in 350,445,15,18 (extra or missing) — accepted: popup arrow cap [popup@appearance-1]
- content: 85 px differ in 309,364,12,18 (extra or missing) — accepted: popup arrow cap [popup@appearance-1]
- content: 79 px differ in 315,336,6,18 (extra or missing) — accepted: popup arrow cap [popup@appearance-1]
- content: 76 px differ in 482,411,6,21 (extra or missing) — accepted: popup arrow cap [popup@appearance-1]
- content: 52 px differ in 465,411,3,20 (extra or missing) — accepted: popup arrow cap [popup@appearance-1]
- content: 28 px differ in 267,274,3,14 (extra or missing) — accepted: radio rim antialiasing [radio-on@appearance-1]
- content: 24 px differ in 54,5,4,11 (extra or missing) — accepted: minimise light rim [gadget.minimize-active]
- content: 23 px differ in 45,5,4,11 (extra or missing) — accepted: minimise light rim [gadget.minimize-active]
- content: 19 px differ in 472,415,7,4 (extra or missing) — accepted: popup arrow cap [popup@appearance-1]
- content: 18 px differ in 472,423,7,4 (extra or missing) — accepted: popup arrow cap [popup@appearance-1]
- content: 14 px differ in 23,6,3,10 (extra or missing) — accepted: close light rim [gadget.close-active]
- content: 14 px differ in 350,443,14,1 (extra or missing) — accepted: popup arrow cap [popup@appearance-1]
- content: 13 px differ in 33,6,3,10 (extra or missing) — accepted: close light rim [gadget.close-active]
- content: 13 px differ in 267,223,3,8 (extra or missing) — accepted: radio rim antialiasing [radio-off@appearance-1]
- content: 10 px differ in 309,334,9,2 (extra or missing) — accepted: popup arrow cap [popup@appearance-1]
- content: 9 px differ in 268,295,2,6 (extra or missing) — accepted: radio rim antialiasing [radio-off@appearance-1]
- content: 9 px differ in 309,362,9,1 (extra or missing) — accepted: popup arrow cap [popup@appearance-1]
- content: 7 px differ in 267,241,3,3 (extra or missing) — accepted: radio rim antialiasing [radio-on@appearance-1]
- content: 6 px differ in 251,335,3,4 (extra or missing) — accepted: popup left cap rim [popup@appearance-1]
- content: 6 px differ in 251,363,3,4 (extra or missing) — accepted: popup left cap rim [popup@appearance-1]
- content: 6 px differ in 251,412,3,4 (extra or missing) — accepted: popup left cap rim [popup@appearance-1]
- content: 5 px differ in 49,17,5,1 (extra or missing) — accepted: minimise light rim [gadget.minimize-active]
- content: 5 px differ in 251,428,3,3 (extra or missing) — accepted: popup left cap rim [popup@appearance-1]
- content: 4 px differ in 267,303,3,2 (extra or missing) — accepted: radio rim antialiasing [radio-off@appearance-1]

## Regions that differ

- 325,334,14,21: 230 px
- 325,362,14,21: 230 px
- 367,443,13,21: 218 px
- 350,445,15,18: 214 px
- 309,364,12,18: 85 px
- 315,336,6,18: 79 px
- 482,411,6,21: 76 px
- 465,411,3,20: 52 px
- 267,274,3,14: 28 px
- 54,5,4,11: 24 px
- 45,5,4,11: 23 px
- 472,415,7,4: 19 px
- 472,423,7,4: 18 px
- 23,6,3,10: 14 px
- 350,443,14,1: 14 px
- 33,6,3,10: 13 px
- 267,223,3,8: 13 px
- 309,334,9,2: 10 px
- 268,295,2,6: 9 px
- 309,362,9,1: 9 px
- 267,241,3,3: 7 px
- 251,335,3,4: 6 px
- 251,363,3,4: 6 px
- 251,412,3,4: 6 px
- 49,17,5,1: 5 px
- 251,428,3,3: 5 px
- 267,303,3,2: 4 px

## Deviations (deliberate)

- Labels, popup titles and the popups' swatch pictures are masked (substitute font; swatches not built). The popups' caps and the radios' rims are the recorded part deviations (popup@appearance-1, radio-on/off@appearance-1). The window is laid out at the reference's own pixels (PaneCanvas).
