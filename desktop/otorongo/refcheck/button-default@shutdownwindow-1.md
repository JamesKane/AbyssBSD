# refcheck: button-default@shutdownwindow-1

- Verdict: **PASS**
- Date: 2026-11-28
- Reference: `shutdownwindow-1`, crop 353,115,94,23
- Part: `button.default`, state `normal`, size regular, label "Shut Down"
- Method: the part rendered over black and over white (scene recipes), alpha recovered, and composited over a clean background taken from reference column(s) 345 at the same rows (the reference's pinstripe phase), then compared with the crop. (`part` over the reference crop counts translucent pixels twice; see refcheck/parts-controls.md.)
- Render: git `2c37412+dirty`
- Size: 94×23
- Differing pixels: 1.75 %
- Bars: ΔE ≤ 2.0 fills, ≤ 3.0 gradients (OKLab ×100); geometry 0 px; regions ≥ 4 px over 48

## Geometry

| Line | Paired (ref→render) | Missing | Extra |
|---|---|---|---|
| row 10 | 1→1 2→2 92→92 93→93 | [] | [] |
| column 43 | 1→1 20→20 21→21 22→22 | [] | [] |

## Colour

| Point | Reference | Render | ΔE |
|---|---|---|---|
| 43,1 | #d2d3ec | #d2d3ec | 0.00 |
| 43,4 | #88b4e1 | #88b4e1 | 0.00 |
| 43,7 | #77ace0 | #77ace0 | 0.00 |
| 43,8 | #478fd8 | #478fd8 | 0.00 |
| 43,12 | #69aaeb | #69aaeb | 0.00 |
| 43,16 | #86c7ff | #86c7ff | 0.00 |
| 43,19 | #95dbff | #95dbff | 0.00 |
| 43,21 | #b8b8b8 | #b5b5b5 | 0.95 |
| 43,22 | #f4f4f4 | #f4f4f4 | 0.00 |
| 2,10 (gradient) | #014bbf | #1251ba | 1.89 |
| 5,10 (gradient) | #257ad2 | #2f71c9 | 2.56 |
| 8,10 (gradient) | #448fda | #4e91da | 1.07 |
| 5,16 (gradient) | #56a3f6 | #66a6ec | 2.34 |
| 5,4 (gradient) | #2033b0 | #1638aa | 1.47 |

## Deviations (deliberate)

- font: Noto Sans substitutes for Lucida Grande (label masked; ink box within 1 px)
- one frame of the default button's pulse, as captured; the pulse itself (an animation) is AppKit's (Phase 3)
- cap shading is modelled as a horizontal band plus a thick upper rim; individual cap pixels differ by up to ΔE ~3 (all sampled cap points pass)
