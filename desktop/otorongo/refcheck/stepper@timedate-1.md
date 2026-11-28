# refcheck: stepper@timedate-1

- Verdict: **PASS**
- Date: 2026-11-28
- Reference: `timedate-1`, crop 464,154,15,24
- Part: `stepper`, state `normal`, size regular
- Method: the part rendered over black and over white (scene recipes), alpha recovered, and composited over a clean background taken from reference column(s) 480 at the same rows (the reference's pinstripe phase), then compared with the crop. (`part` over the reference crop counts translucent pixels twice; see refcheck/parts-controls.md.)
- Render: git `4bb81de+dirty`
- Size: 15×24
- Differing pixels: 0.00 %
- Bars: ΔE ≤ 2.0 fills, ≤ 3.0 gradients (OKLab ×100); geometry 0 px; regions ≥ 4 px over 48

## Geometry

| Line | Paired (ref→render) | Missing | Extra |
|---|---|---|---|
| row 10 | 2→2 13→13 | [] | [] |
| column 4 | 1→1 20→20 21→21 22→22 23→23 | [] | [] |
| column 7 | 1→1 3→3 4→4 7→7 14→14 17→17 18→18 21→21 22→22 23→23 | [] | [] |

## Colour

| Point | Reference | Render | ΔE |
|---|---|---|---|
| 4,1 | #e3e3e3 | #e9e9e9 | 1.82 |
| 4,4 | #ededed | #ededed | 0.00 |
| 4,9 | #eaeaea | #ebebeb | 0.30 |
| 4,10 | #dddddd | #e0e0e0 | 0.92 |
| 4,14 | #ececec | #eeeeee | 0.60 |
| 4,19 | #fefefe | #ffffff | 0.30 |
| 4,22 | #dcdcdc | #d6d6d6 | 1.84 |
| 4,23 | #fdfdfd | #fcfcfc | 0.30 |
| 7,8 | #ececec | #ececec | 0.00 |
| 7,12 | #e9e9e9 | #e9e9e9 | 0.00 |
| 2,10 (gradient) | #d2d2d2 | #d3d3d3 | 0.31 |
| 12,10 (gradient) | #d2d2d2 | #d3d3d3 | 0.31 |
| 0,10 | #c9c9c9 | #c6c6c6 | 0.93 |

## Deviations (deliberate)

- arrows: Jaguar's arrow glyphs are hand-hinted bitmaps; ours are vector triangles of the same box (5 px wide, 4 tall), so on rows 4-6 and 14-16 anti-aliasing differs by up to 0x18 (not on the checked scan lines)
- side shading next to the rim modelled as a linear band; Jaguar's is lighter at the top rows
