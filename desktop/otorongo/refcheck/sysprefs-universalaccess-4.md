# refcheck: sysprefs-universalaccess-4

- Verdict: **PASS with accepted deviations**
- Date: 2026-12-17
- Reference: `accessibility-4`
- Render: git `66c6cf2+dirty`
- Theme: `/home/jkane/Projects/desktop/Otorongo/Packages/otorongo-appearance/Sources/Appearance/Themes/Aqua` (OTO_THEME_DIR)
- Size: 623×609
- Differing pixels: 0.07 %
- Bars: ΔE ≤ 2.0 fills, ≤ 3.0 gradients (OKLab ×100); geometry 0 px; regions ≥ 4 px over 48

## Accepted differences

Each lies inside a region the recipe accepts, citing the record whose deviations accept it.

- content: 24 px differ in 54,5,4,11 (extra or missing) — accepted: minimise light rim [gadget.minimize-active]
- content: 23 px differ in 45,5,4,11 (extra or missing) — accepted: minimise light rim [gadget.minimize-active]
- content: 17 px differ in 312,425,5,12 (extra or missing) — accepted: small push button cap rim [button-small@accessibility-3]
- content: 14 px differ in 23,6,3,10 (extra or missing) — accepted: close light rim [gadget.close-active]
- content: 13 px differ in 33,6,3,10 (extra or missing) — accepted: close light rim [gadget.close-active]
- content: 7 px differ in 247,314,4,2 (extra or missing) — accepted: slider track end cap highlight [slider@power-1]
- content: 7 px differ in 247,368,4,2 (extra or missing) — accepted: slider track end cap highlight [slider@power-1]
- content: 5 px differ in 49,17,5,1 (extra or missing) — accepted: minimise light rim [gadget.minimize-active]
- content: 4 px differ in 481,425,3,2 (extra or missing) — accepted: small push button cap rim [button-small@accessibility-3]

## Regions that differ

- 54,5,4,11: 24 px
- 45,5,4,11: 23 px
- 312,425,5,12: 17 px
- 23,6,3,10: 14 px
- 33,6,3,10: 13 px
- 247,314,4,2: 7 px
- 247,368,4,2: 7 px
- 49,17,5,1: 5 px
- 481,425,3,2: 4 px

## Deviations (deliberate)

- Labels, check box titles, radio titles, the tab labels and the tab strip as a whole (tab widths follow the label's width, and the substitute font is wider), button titles and the big buttons' titles are masked. The pane's edge, band and shadow, the bevel buttons' own pictures, check boxes, radios, sliders and small buttons are checked. Maximum Speed has 11 stops (the reference shows 11 ticks), Initial Delay 5. The small button is button.small (button-small@accessibility-3).
