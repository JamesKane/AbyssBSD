# refcheck: dock-live@empty

- Verdict: **PASS**
- Date: 2026-11-30
- Reference: `empty`, crop 70,690,90,78
- Render: git `a2b7330+dirty`
- Theme: `/home/jkane/Projects/desktop/Otorongo/Packages/otorongo-appearance/Sources/Appearance/Themes/Aqua` (OTO_THEME_DIR)
- Size: 90×78
- Differing pixels: 0.00 %
- Bars: ΔE ≤ 2.0 fills, ≤ 3.0 gradients (OKLab ×100); geometry 0 px; regions ≥ 4 px over 48

## Geometry

| Line | Paired (ref→render) | Missing | Extra |
|---|---|---|---|
| row 3 |  | [] | [] |
| row 4 | 6→6 | [] | [] |
| row 74 | 6→6 40→40 41→41 44→44 45→45 | [] | [] |

## Colour

| Point | Reference | Render | ΔE |
|---|---|---|---|
| 6,4 | #8c9cbf | #8c9dbf | 0.28 |
| 8,4 | #8c9cc0 | #8c9dbf | 0.36 |
| 8,30 | #7489b2 | #7489b2 | 0.00 |
| 8,50 | #7488b1 | #7489b2 | 0.28 |
| 5,30 | #13316b | #14326c | 0.36 |
| 42,75 | #000000 | #000000 | 0.00 |

## Deviations (deliberate)

- icons are Tango's, not Apple's (LICENSES.md), masked: each tile from y695 to y760
- drawn over the flat colour of empty's desktop beside the Dock's left end
