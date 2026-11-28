# refcheck: menubar

- Verdict: **FAIL**
- Date: 2026-11-28
- Reference: `empty`, crop 0,0,1024,22
- Render: git `2c37412+dirty`
- Size: 1024×22
- Differing pixels: 0.15 %
- Bars: ΔE ≤ 2.0 fills, ≤ 3.0 gradients (OKLab ×100); geometry 0 px; regions ≥ 4 px over 48

## Failures

- geometry: row 0: edges moved (4→1, 1020→1021, 1021→1022, 1022→1023)
- geometry: row 0: edges missing in the render at [5]
- geometry: row 2: edges moved (1022→1023)
- geometry: row 2: edges missing in the render at [2, 1023]
- geometry: column 2: edges missing in the render at [2]
- geometry: column 1021: edges missing in the render at [2]
- content: 8 px differ in 0,0,5,4 (extra or missing)
- content: 7 px differ in 1020,0,4,4 (extra or missing)

## Geometry

| Line | Paired (ref→render) | Missing | Extra |
|---|---|---|---|
| row 0 | 2→2 3→3 4→1 1020→1021 1021→1022 1022→1023 | [5] | [] |
| row 2 | 1→1 1022→1023 | [2, 1023] | [] |
| row 10 |  | [] | [] |
| row 20 |  | [] | [] |
| row 21 |  | [] | [] |
| column 2 | 1→1 20→20 21→21 | [2] | [] |
| column 500 | 20→20 21→21 | [] | [] |
| column 1021 | 1→1 20→20 21→21 | [2] | [] |

## Colour

| Point | Reference | Render | ΔE |
|---|---|---|---|
| 500,0 | #e9e9e9 | #e9e9e9 | 0.00 |
| 500,1 | #ffffff | #ffffff | 0.00 |
| 500,2 | #ffffff | #ffffff | 0.00 |
| 500,3 | #fafafa | #fafafa | 0.00 |
| 500,20 | #d4d4d4 | #d4d4d4 | 0.00 |
| 500,21 | #757575 | #757575 | 0.00 |
| 0,0 | #000000 | #000000 | 0.00 |
| 1023,0 | #000000 | #000000 | 0.00 |

## Regions that differ

- 0,0,5,4: 8 px
- 1020,0,4,4: 7 px

## Deviations (deliberate)

- screen corners: antialiasing of the 4 px black corner rounds within 1 px
