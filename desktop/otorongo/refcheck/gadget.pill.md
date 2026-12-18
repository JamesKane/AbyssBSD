# refcheck: gadget.pill

- Verdict: **FAIL**
- Date: 2026-11-28
- Reference: `menu-1`, crop 580,6,20,10
- Render: git `2c37412+dirty`
- Size: 20×10
- Differing pixels: 1.00 %
- Bars: ΔE ≤ 2.0 fills, ≤ 3.0 gradients (OKLab ×100); geometry 0 px; regions ≥ 4 px over 48

## Failures

- geometry: row 1: edges moved (16→17, 17→18, 18→19)
- geometry: row 1: edges missing in the render at [4, 19]
- geometry: row 8: edges moved (16→17, 17→18, 18→19)
- geometry: row 8: edges missing in the render at [4, 19]
- colour: (0,5) #929292 vs #848484, ΔE 4.66 > 2.0

## Geometry

| Line | Paired (ref→render) | Missing | Extra |
|---|---|---|---|
| row 1 | 1→1 2→2 3→3 16→17 17→18 18→19 | [4, 19] | [] |
| row 5 | 1→1 19→19 | [] | [] |
| row 8 | 1→1 2→2 3→3 16→17 17→18 18→19 | [4, 19] | [] |
| column 10 | 1→1 3→3 6→6 9→9 | [] | [] |

## Colour

| Point | Reference | Render | ΔE |
|---|---|---|---|
| 10,0 | #555555 | #555555 | 0.00 |
| 10,1 | #f7f7f7 | #f7f7f7 | 0.00 |
| 10,3 | #d8d8d8 | #d9d9d9 | 0.31 |
| 10,4 | #cacaca | #cbcbcb | 0.31 |
| 10,5 | #e0e0e0 | #dfdfdf | 0.30 |
| 10,6 | #f9f9f9 | #f9f9f9 | 0.00 |
| 10,7 | #ffffff | #ffffff | 0.00 |
| 10,9 | #3c3c3c | #3c3c3c | 0.00 |
| 0,5 | #929292 | #848484 | 4.66 |

## Deviations (deliberate)

- the capsule's corner curvature differs by up to 1 px at rows 1 and 8 (end caps); body and rim colours match within 2 dE except the side rim (4.7 dE)
