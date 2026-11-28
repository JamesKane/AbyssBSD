# refcheck: button-regular@shutdownwindow-1

- Verdict: **PASS**
- Date: 2026-11-28
- Reference: `shutdownwindow-1`, crop 248,115,93,23
- Part: `button`, state `normal`, size regular, label "Cancel"
- Method: the part rendered over black and over white (scene recipes), alpha recovered, and composited over a clean background taken from reference column(s) 241 at the same rows (the reference's pinstripe phase), then compared with the crop. (`part` over the reference crop counts translucent pixels twice; see refcheck/parts-controls.md.)
- Render: git `4bb81de+dirty`
- Size: 93×23
- Differing pixels: 0.86 %
- Bars: ΔE ≤ 2.0 fills, ≤ 3.0 gradients (OKLab ×100); geometry 0 px; regions ≥ 4 px over 48

## Geometry

| Line | Paired (ref→render) | Missing | Extra |
|---|---|---|---|
| row 10 | 1→1 2→2 91→91 92→92 | [] | [] |
| column 15 | 1→1 20→20 21→21 22→22 | [] | [] |
| column 80 | 1→1 20→20 21→21 22→22 | [] | [] |

## Colour

| Point | Reference | Render | ΔE |
|---|---|---|---|
| 15,1 | #f5f5f5 | #f3f3f3 | 0.60 |
| 15,4 | #eaeaea | #eaeaea | 0.00 |
| 15,8 | #dedede | #e0e0e0 | 0.61 |
| 15,12 | #efefef | #efefef | 0.00 |
| 15,17 | #ffffff | #ffffff | 0.00 |
| 15,19 | #ffffff | #ffffff | 0.00 |
| 15,21 | #b9b9b9 | #b5b5b5 | 1.27 |
| 15,22 | #f5f5f5 | #f4f4f4 | 0.30 |
| 0,10 | #cccccc | #cecece | 0.62 |
| 2,10 (gradient) | #c3c3c3 | #c2c2c2 | 0.31 |
| 5,10 (gradient) | #d8d8d8 | #d8d8d8 | 0.00 |
| 90,10 (gradient) | #c3c3c3 | #c2c2c2 | 0.31 |

## Deviations (deliberate)

- font: Noto Sans substitutes for Lucida Grande (label masked)
- cap rim anti-aliasing: Jaguar's gel rim is ~1.5-2 px thick around the upper curves; ours is a 1-px stroke, up to 0x10 lighter there (curves only, not on the checked scan lines)
- the 8-px horizontal texture inside Jaguar's button bitmap (±3 levels) is not reproduced; rows use its mean
