# refcheck: window.titlebar-active

- Verdict: **FAIL**
- Date: 2026-11-28
- Reference: `menu-1`, crop 14,0,595,23
- Render: git `d5c3163+dirty`
- Size: 595×23
- Differing pixels: 0.00 %
- Bars: ΔE ≤ 2.0 fills, ≤ 3.0 gradients (OKLab ×100); geometry 0 px; regions ≥ 4 px over 48

## Failures

- geometry: row 1: edges moved (1→2, 594→593)
- geometry: row 2: extra edges in the render at [1, 594]
- geometry: row 3: edges missing in the render at [1, 594]
- geometry: column 0: edges moved (2→4)
- geometry: column 0: edges missing in the render at [4]
- geometry: column 1: edges moved (1→2)
- geometry: column 593: edges moved (1→2)
- geometry: column 594: edges moved (2→4)
- geometry: column 594: edges missing in the render at [4]

## Geometry

| Line | Paired (ref→render) | Missing | Extra |
|---|---|---|---|
| row 0 |  | [] | [] |
| row 1 | 1→2 3→3 592→592 594→593 | [] | [] |
| row 2 | 2→2 593→593 | [] | [1, 594] |
| row 3 |  | [1, 594] | [] |
| row 4 |  | [] | [] |
| row 6 |  | [] | [] |
| row 11 |  | [] | [] |
| row 20 |  | [] | [] |
| row 22 |  | [] | [] |
| column 0 | 2→4 22→22 | [4] | [] |
| column 1 | 1→2 3→3 22→22 | [] | [] |
| column 2 | 1→1 2→2 22→22 | [] | [] |
| column 593 | 1→2 3→3 22→22 | [] | [] |
| column 594 | 2→4 22→22 | [4] | [] |

## Colour

| Point | Reference | Render | ΔE |
|---|---|---|---|
| 150,1 | #ffffff | #fbfbfb | 1.19 |
| 150,5 | #f1f1f1 | #f1f1f1 | 0.00 |
| 150,12 | #e6e6e6 | #e6e6e6 | 0.00 |
| 150,21 | #dedede | #dedede | 0.00 |
| 150,22 | #7f7f7f | #7f7f7f | 0.00 |
| 0,15 | #f6f6f6 | #f5f5f5 | 0.30 |
| 1,15 | #f2f2f2 | #f1f1f1 | 0.30 |
| 2,15 | #ebebeb | #ececec | 0.30 |
| 594,15 | #f6f6f6 | #f5f5f5 | 0.30 |

## Deviations (deliberate)

- top corners: the antialiased edge ring sits within 1 px of the reference's (rows 1-3, columns 0-2 and 593-594); every row colour, the side sheen, the top edge and the #7f7f7f line match
