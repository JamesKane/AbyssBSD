# refcheck: sysprefs-universalaccess-3

- Verdict: **PASS with accepted deviations**
- Date: 2026-12-17
- Reference: `accessibility-3`
- Render: git `66c6cf2+dirty`
- Theme: `/home/jkane/Projects/desktop/Otorongo/Packages/otorongo-appearance/Sources/Appearance/Themes/Aqua` (OTO_THEME_DIR)
- Size: 623×609
- Differing pixels: 0.07 %
- Bars: ΔE ≤ 2.0 fills, ≤ 3.0 gradients (OKLab ×100); geometry 0 px; regions ≥ 4 px over 48

## Accepted differences

Each lies inside a region the recipe accepts, citing the record whose deviations accept it.

- content: 24 px differ in 54,5,4,11 (extra or missing) — accepted: minimise light rim [gadget.minimize-active]
- content: 23 px differ in 45,5,4,11 (extra or missing) — accepted: minimise light rim [gadget.minimize-active]
- content: 14 px differ in 23,6,3,10 (extra or missing) — accepted: close light rim [gadget.close-active]
- content: 13 px differ in 33,6,3,10 (extra or missing) — accepted: close light rim [gadget.close-active]
- content: 7 px differ in 310,408,4,2 (extra or missing) — accepted: slider track end cap highlight [slider@power-1]
- content: 5 px differ in 49,17,5,1 (extra or missing) — accepted: minimise light rim [gadget.minimize-active]
- content: 4 px differ in 444,457,1,4 (extra or missing) — accepted: small push button cap rim [button-small@accessibility-3]
- content: 4 px differ in 556,457,1,4 (extra or missing) — accepted: small push button cap rim [button-small@accessibility-3]

## Regions that differ

- 54,5,4,11: 24 px
- 45,5,4,11: 23 px
- 23,6,3,10: 14 px
- 33,6,3,10: 13 px
- 310,408,4,2: 7 px
- 49,17,5,1: 5 px
- 444,457,1,4: 4 px
- 556,457,1,4: 4 px

## Deviations (deliberate)

- Labels, check box titles, radio titles, the tab labels and the tab strip as a whole (tab widths follow the label's width, and the substitute font is wider), button titles and the big buttons' titles are masked. The pane's edge, band and shadow, the bevel buttons' own pictures, check boxes, radios, sliders and small buttons are checked. The sliders' tracks are graduated from the start (NSSlider.limitValue = 0). The two small push buttons use the new theme part button.small (a derivation of button, recorded in button-small@accessibility-3, whose cap-corner differences are accepted here).
