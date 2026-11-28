# refcheck: checkbox-off@display-1

- Verdict: **PASS**
- Date: 2026-11-28
- Reference: `display-1`, crop 276,301,18,18
- Part: `checkbox`, state `normal`, size regular
- Method: the part rendered over black and over white (scene recipes), alpha recovered, and composited over a clean background taken from reference column(s) 272 at the same rows (the reference's pinstripe phase), then compared with the crop. (`part` over the reference crop counts translucent pixels twice; see refcheck/parts-controls.md.)
- Render: git `2c37412+dirty`
- Size: 18×18
- Differing pixels: 0.00 %
- Bars: ΔE ≤ 2.0 fills, ≤ 3.0 gradients (OKLab ×100); geometry 0 px; regions ≥ 4 px over 48

## Geometry

| Line | Paired (ref→render) | Missing | Extra |
|---|---|---|---|
| row 9 | 1→1 2→2 3→3 15→15 16→16 17→17 | [] | [] |
| column 9 | 2→2 3→3 15→15 16→16 17→17 | [] | [] |

## Colour

| Point | Reference | Render | ΔE |
|---|---|---|---|
| 9,3 | #fcfcfc | #fcfcfc | 0.00 |
| 9,5 | #efefef | #efefef | 0.00 |
| 9,8 | #d9d9d9 | #dadada | 0.31 |
| 9,11 | #ededed | #ededed | 0.00 |
| 9,13 | #ffffff | #ffffff | 0.00 |
| 9,16 | #bbbbbb | #b9b9b9 | 0.63 |
| 9,17 | #ebebeb | #ebebeb | 0.00 |
| 1,9 | #d6d6d6 | #d9d9d9 | 0.92 |
| 3,9 (gradient) | #dadada | #dfdfdf | 1.53 |

## Deviations (deliberate)

None recorded.
