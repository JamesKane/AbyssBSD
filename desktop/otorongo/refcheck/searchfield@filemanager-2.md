# refcheck: searchfield@filemanager-2

- Verdict: **PASS**
- Date: 2026-11-28
- Reference: `filemanager-2`, crop 487,34,120,20
- Part: `searchfield`, state `normal`, size regular
- Method: the part rendered over black and over white (scene recipes), alpha recovered, and composited over a clean background taken from reference column(s) 470 at the same rows (the reference's pinstripe phase), then compared with the crop. (`part` over the reference crop counts translucent pixels twice; see refcheck/parts-controls.md.)
- Render: git `5ae40a2+dirty`
- Size: 120×20
- Differing pixels: 0.00 %
- Bars: ΔE ≤ 2.0 fills, ≤ 3.0 gradients (OKLab ×100); geometry 0 px; regions ≥ 4 px over 48

## Geometry

| Line | Paired (ref→render) | Missing | Extra |
|---|---|---|---|
| row 10 | 1→1 119→119 | [] | [] |
| column 60 | 1→1 2→2 19→19 | [] | [] |

## Colour

| Point | Reference | Render | ΔE |
|---|---|---|---|
| 60,0 | #6d6d6d | #6d6d6d | 0.00 |
| 60,1 | #bebebe | #bfbfbf | 0.31 |
| 60,2 | #efefef | #f0f0f0 | 0.30 |
| 60,3 | #ffffff | #ffffff | 0.00 |
| 60,10 | #ffffff | #ffffff | 0.00 |
| 60,18 | #fcfcfc | #ffffff | 0.89 |
| 60,19 | #e3e3e3 | #e3e3e3 | 0.00 |
| 1,10 (gradient) | #e6e6e6 | #e5e5e5 | 0.30 |
| 3,16 (gradient) | #d6d6d6 | #dadada | 1.23 |
| 116,10 (gradient) | #ffffff | #ffffff | 0.00 |

## Deviations (deliberate)

- cap curves: Jaguar's rim is ~2 px thick around the upper-left and upper-right curves (rows 1-5); ours is a 1-px stroke, up to 0x1c lighter there (column 5's edges pair 2 px apart; not on the checked lines)
