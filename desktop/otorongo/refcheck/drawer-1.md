# refcheck: drawer-1

- Verdict: **PASS**
- Date: 2026-12-02
- Reference: `mail-1`, crop 625,26,196,472
- Render: git `6170141+dirty`
- Theme: `/home/jkane/Projects/desktop/Otorongo/Packages/otorongo-appearance/Sources/Appearance/Themes/Aqua` (OTO_THEME_DIR)
- Size: 196×472
- Differing pixels: 0.00 %
- Bars: ΔE ≤ 2.0 fills, ≤ 3.0 gradients (OKLab ×100); geometry 0 px; regions ≥ 4 px over 48

## Geometry

| Line | Paired (ref→render) | Missing | Extra |
|---|---|---|---|
| row 300 | 190→190 191→191 195→195 | [] | [] |
| column 100 | 1→1 2→2 3→3 7→7 8→8 467→467 | [] | [] |

## Colour

| Point | Reference | Render | ΔE |
|---|---|---|---|
| 190,100 | #c3c3c3 | #c3c3c3 | 0.00 |
| 193,100 | #ececec | #ececec | 0.00 |
| 195,100 | #b8b8b8 | #b8b8b8 | 0.00 |
| 100,3 | #dbdbdb | #dbdbdb | 0.00 |
| 100,468 | #ececec | #ececec | 0.00 |
| 100,470 | #e6e6e6 | #e6e6e6 | 0.00 |
| 100,1 | #a3a3a3 | #a3a3a3 | 0.00 |
| 100,5 | #dcdcdc | #dcdcdc | 0.00 |

## Deviations (deliberate)

- the drawer's left edge (under the parent's window and shadow), the four rounded outer corners and the list's rows are masked; the parts' bands and lines are checked
