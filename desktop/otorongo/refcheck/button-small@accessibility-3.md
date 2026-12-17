# refcheck: button-small@accessibility-3

- Verdict: **FAIL**
- Date: 2026-12-17
- Reference: `accessibility-3`, crop 444,452,113,20
- Render: git `66c6cf2+dirty`
- Theme: `/home/jkane/Projects/desktop/Otorongo/Packages/otorongo-appearance/Sources/Appearance/Themes/Aqua` (OTO_THEME_DIR)
- Size: 113×20
- Differing pixels: 1.73 %
- Bars: ΔE ≤ 2.0 fills, ≤ 3.0 gradients (OKLab ×100); geometry 0 px; regions ≥ 4 px over 48

## Failures

- geometry: row 3: edge missing in the render at 1
- geometry: row 3: edge missing in the render at 5
- geometry: row 3: edge missing in the render at 108
- geometry: row 3: edge missing in the render at 112
- content: 6 px differ in 0,5,1,6 (extra or missing)
- content: 6 px differ in 112,5,1,6 (extra or missing)

## Geometry

| Line | Paired (ref→render) | Missing | Extra |
|---|---|---|---|
| row 3 | 2→2 3→3 4→4 109→109 110→110 111→111 | [1, 5, 108, 112] | [] |
| column 20 | 1→1 17→17 18→18 19→19 | [] | [] |

## Regions that differ

- 0,5,1,6: 6 px
- 112,5,1,6: 6 px

## Deviations (deliberate)

- button.small is derived from button (18 px body, frame 20) and fitted by the edge at row 3, not measured pixel by pixel: the cap corners' rim anti-aliasing differs (about 6 px in each side column at rows 5-10, and the row-3 edge pairs 1-5 px off). The title is masked (substitute font). Only the one reference (accessibility-3 'Set Key Repeat…', also accessibility-4).
