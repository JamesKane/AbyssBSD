# refcheck: popup-disabled@display-1

- Verdict: **PASS**
- Date: 2026-11-28
- Reference: `display-1`, crop 369,182,181,23
- Part: `popup`, state `disabled`, size regular
- Method: the part rendered over black and over white (scene recipes), alpha recovered, and composited over a clean background taken from reference column(s) 365 at the same rows (the reference's pinstripe phase), then compared with the crop. (`part` over the reference crop counts translucent pixels twice; see refcheck/parts-controls.md.)
- Render: git `2c37412+dirty`
- Size: 181×23
- Differing pixels: 0.00 %
- Bars: ΔE ≤ 2.0 fills, ≤ 3.0 gradients (OKLab ×100); geometry 0 px; regions ≥ 4 px over 48

## Geometry

| Line | Paired (ref→render) | Missing | Extra |
|---|---|---|---|
| row 10 | 159→159 | [] | [] |
| column 90 | 1→1 20→20 21→21 22→22 | [] | [] |
| column 163 | 1→1 20→20 21→21 22→22 | [] | [] |

## Colour

| Point | Reference | Render | ΔE |
|---|---|---|---|
| 90,1 | #f2f2f2 | #f3f3f3 | 0.30 |
| 90,4 | #efefef | #efefef | 0.00 |
| 90,9 | #e4e4e4 | #e5e5e5 | 0.30 |
| 90,12 | #eeeeee | #eeeeee | 0.00 |
| 90,17 | #f2f2f2 | #f3f3f3 | 0.30 |
| 90,19 | #ffffff | #ffffff | 0.00 |
| 90,20 | #a1a1a1 | #a3a3a3 | 0.65 |
| 90,21 | #d6d6d6 | #d8d8d8 | 0.61 |
| 163,3 | #f3f3f3 | #f0f0f0 | 0.90 |
| 163,9 | #dadada | #d8d8d8 | 0.61 |
| 163,15 | #f3f3f3 | #f1f1f1 | 0.60 |
| 159,10 (gradient) | #d3d3d3 | #cccccc | 2.16 |
| 1,10 (gradient) | #d6d6d6 | #d5d5d5 | 0.31 |

## Deviations (deliberate)

- title ("85 Hertz") masked: content in a substitute font
- disabled: body, rims and arrows at 50 %, the cap a grey gel at 60 % (solved from the reference against its pinstripe); shadow clipped to outside the body, as draw lists have no group alpha
