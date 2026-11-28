# refcheck: checkbox-off@display-1

- Verdict: **PASS**
- Date: 2026-11-28
- Reference: `display-1`, crop 276,301,18,18
- Render: git `0675571+dirty`
- Theme: `Packages/otorongo-appearance/Sources/Appearance/Themes/Aqua` (OTO_THEME_DIR)
- Size: 18×18
- Differing pixels: 0.00 %
- Bars: ΔE ≤ 2.0 fills, ≤ 3.0 gradients (OKLab ×100); geometry 0 px; regions ≥ 4 px over 48

## Geometry

| Line | Paired (ref→render) | Missing | Extra |
|---|---|---|---|
| row 9 | 2→2 3→3 15→15 | [] | [] |
| column 9 | 2→2 3→3 | [] | [] |

## Colour

| Point | Reference | Render | ΔE |
|---|---|---|---|
| 9,3 | #fcfcfc | #fcfcfc | 0.00 |
| 9,5 | #efefef | #efefef | 0.00 |
| 9,8 | #d9d9d9 | #dadada | 0.31 |
| 9,11 | #ededed | #ededed | 0.00 |
| 9,13 | #ffffff | #ffffff | 0.00 |

## Deviations (deliberate)

None recorded.

## Notes

- Method: the part over the reference crop, with the translucent outer
  shadow masked (that method counts translucency twice,
  refcheck/parts-controls.md); the shadow is judged over a real background
  by the live check `appkit-checkbox-off@display-1`, which passes.
- 2026-11-28 (PHASE3 §12 review): the side shadow became a vertical gradient
  measured from display-1 and power-1 (it darkens down the box and fades at
  its foot); re-recorded on that render.
