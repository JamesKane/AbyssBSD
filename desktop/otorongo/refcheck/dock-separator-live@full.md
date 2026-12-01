# refcheck: dock-separator-live@full

- Verdict: **PASS**
- Date: 2026-11-30
- Reference: `full`, crop 776,718,20,44
- Render: git `ded7034+dirty`
- Theme: `/home/jkane/Projects/desktop/Otorongo/Packages/otorongo-appearance/Sources/Appearance/Themes/Aqua` (OTO_THEME_DIR)
- Size: 20×44
- Differing pixels: 0.00 %
- Bars: ΔE ≤ 2.0 fills, ≤ 3.0 gradients (OKLab ×100); geometry 0 px; regions ≥ 4 px over 48

## Geometry

| Line | Paired (ref→render) | Missing | Extra |
|---|---|---|---|
| row 22 | 10→10 11→11 | [] | [] |

## Colour

| Point | Reference | Render | ΔE |
|---|---|---|---|
| 9,22 | #98b1d0 | #99b3d2 | 0.58 |
| 10,22 | #295389 | #275288 | 0.40 |
| 11,22 | #97b0cf | #99b3d2 | 0.89 |

## Deviations (deliberate)

- icons beside it masked
- drawn over the flat colour of the desktop behind the separator
