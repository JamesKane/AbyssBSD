# refcheck: button-regular@power-1

- Verdict: **PASS**
- Date: 2026-11-28
- Reference: `power-1`, crop 444,311,120,23
- Part: `button`, state `normal`, size regular, label "Screen Effects…"
- Method: the part rendered over black and over white (scene recipes), alpha recovered, and composited over a clean background taken from reference column(s) 436 at the same rows (the reference's pinstripe phase), then compared with the crop. (`part` over the reference crop counts translucent pixels twice; see refcheck/parts-controls.md.)
- Render: git `5ae40a2+dirty`
- Size: 120×23
- Differing pixels: 1.11 %
- Bars: ΔE ≤ 2.0 fills, ≤ 3.0 gradients (OKLab ×100); geometry 0 px; regions ≥ 4 px over 48

## Geometry

| Line | Paired (ref→render) | Missing | Extra |
|---|---|---|---|
| row 10 | 2→2 118→118 | [] | [] |
| column 60 | 1→1 20→20 21→21 22→22 | [] | [] |

## Colour

| Point | Reference | Render | ΔE |
|---|---|---|---|
| 60,1 | #f5f5f5 | #f3f3f3 | 0.60 |
| 60,4 | #eaeaea | #eaeaea | 0.00 |
| 60,8 | #dedede | #e0e0e0 | 0.61 |
| 60,12 | #efefef | #efefef | 0.00 |
| 60,17 | #ffffff | #ffffff | 0.00 |
| 60,19 | #ffffff | #ffffff | 0.00 |
| 60,21 | #bcbcbc | #b7b7b7 | 1.58 |
| 60,22 | #e0e0e0 | #e0e0e0 | 0.00 |
| 0,10 | #bbbbbb | #bdbdbd | 0.63 |
| 2,10 (gradient) | #c3c3c3 | #c2c2c2 | 0.31 |
| 5,10 (gradient) | #d8d8d8 | #d8d8d8 | 0.00 |
| 4,17 (gradient) | #9f9f9f | #9f9f9f | 0.00 |
| 117,10 (gradient) | #c3c3c3 | #c2c2c2 | 0.31 |

## Deviations (deliberate)

- font: Noto Sans substitutes for Lucida Grande (label masked); ink box 94 px vs 96, rows identical
- cap rim anti-aliasing: Jaguar's gel rim is ~1.5-2 px thick around the upper curves; ours is a 1-px stroke, up to 0x10 lighter there (curves only, not on the checked scan lines)
- the 8-px horizontal texture inside Jaguar's button bitmap (±3 levels) is not reproduced; rows use its mean
