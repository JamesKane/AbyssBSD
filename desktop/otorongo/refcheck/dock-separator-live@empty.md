# refcheck: dock-separator-live@empty

- Verdict: **PASS**
- Date: 2026-11-30
- Reference: `empty`, crop 790,690,20,78
- Render: git `a2b7330+dirty`
- Theme: `/home/jkane/Projects/desktop/Otorongo/Packages/otorongo-appearance/Sources/Appearance/Themes/Aqua` (OTO_THEME_DIR)
- Size: 20×78
- Differing pixels: 0.00 %
- Bars: ΔE ≤ 2.0 fills, ≤ 3.0 gradients (OKLab ×100); geometry 0 px; regions ≥ 4 px over 48

## Geometry

| Line | Paired (ref→render) | Missing | Extra |
|---|---|---|---|
| row 30 | 10→10 11→11 | [] | [] |

## Colour

| Point | Reference | Render | ΔE |
|---|---|---|---|
| 9,30 | #97b1cf | #99b3d2 | 0.69 |
| 10,30 | #285488 | #275288 | 0.62 |
| 11,30 | #97b1cf | #99b3d2 | 0.69 |
| 10,4 | #29548a | #2a5589 | 0.39 |

## Deviations (deliberate)

- drawn over the flat colour of empty's desktop behind the separator
