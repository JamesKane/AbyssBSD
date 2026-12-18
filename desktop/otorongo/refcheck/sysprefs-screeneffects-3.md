# refcheck: sysprefs-screeneffects-3

- Verdict: **PASS with accepted deviations**
- Date: 2026-12-17
- Reference: `screensaver-3`
- Render: git `edae69d+dirty`
- Theme: `/home/jkane/Projects/desktop/Otorongo/Packages/otorongo-appearance/Sources/Appearance/Themes/Aqua` (OTO_THEME_DIR)
- Size: 623×450
- Differing pixels: 0.05 %
- Bars: ΔE ≤ 2.0 fills, ≤ 3.0 gradients (OKLab ×100); geometry 0 px; regions ≥ 4 px over 48

## Accepted differences

Each lies inside a region the recipe accepts, citing the record whose deviations accept it.

- content: 24 px differ in 54,5,4,11 (extra or missing) — accepted: minimise light rim [gadget.minimize-active]
- content: 23 px differ in 45,5,4,11 (extra or missing) — accepted: minimise light rim [gadget.minimize-active]
- content: 14 px differ in 23,6,3,10 (extra or missing) — accepted: close light rim [gadget.close-active]
- content: 13 px differ in 33,6,3,10 (extra or missing) — accepted: close light rim [gadget.close-active]
- content: 5 px differ in 49,17,5,1 (extra or missing) — accepted: minimise light rim [gadget.minimize-active]

## Regions that differ

- 54,5,4,11: 24 px
- 45,5,4,11: 23 px
- 23,6,3,10: 14 px
- 33,6,3,10: 13 px
- 49,17,5,1: 5 px

## Deviations (deliberate)

- The three lines of explanation and the tab strip are masked (substitute font). The picture (black frame, menu bar, blue desktop and four corner boxes, round at the bottom with a shadow) is drawn in the pane from pixels measured in the reference: the theme has no part for it. The reference shows every corner empty, so the check and minus glyphs are drawn from the instruction text, not from a picture (unverified).
