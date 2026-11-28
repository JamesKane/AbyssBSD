# refcheck: textfield@font-1

- Verdict: **PASS**
- Date: 2026-11-28
- Reference: `font-1`, crop 259,48,45,23
- Part: `textfield`, state `normal`, size regular, label "12"
- Method: the part rendered over black and over white (scene recipes), alpha recovered, and composited over a clean background taken from reference column(s) 255 at the same rows (the reference's pinstripe phase), then compared with the crop. (`part` over the reference crop counts translucent pixels twice; see refcheck/parts-controls.md.)
- Render: git `2c37412+dirty`
- Size: 45×23
- Differing pixels: 0.00 %
- Bars: ΔE ≤ 2.0 fills, ≤ 3.0 gradients (OKLab ×100); geometry 0 px; regions ≥ 4 px over 48

## Geometry

| Line | Paired (ref→render) | Missing | Extra |
|---|---|---|---|
| row 10 | 1→1 | [] | [] |
| column 4 | 1→1 2→2 22→22 | [] | [] |

## Colour

| Point | Reference | Render | ΔE |
|---|---|---|---|
| 4,0 | #7c7c7c | #7c7c7c | 0.00 |
| 4,1 | #c3c3c3 | #c3c3c3 | 0.00 |
| 4,10 | #ffffff | #ffffff | 0.00 |
| 4,22 | #dddddd | #dddddd | 0.00 |
| 0,10 | #c3c3c3 | #c3c3c3 | 0.00 |
| 1,10 | #f0f0f0 | #f0f0f0 | 0.00 |
| 20,1 | #c3c3c3 | #c3c3c3 | 0.00 |
| 20,22 | #dddddd | #dddddd | 0.00 |

## Deviations (deliberate)

- text ("12") masked: content; Jaguar centres this field's value, the part draws the label left at x 4
- the reference's right edge (columns 42-44) lacks the side line, probably clipped by the panel; tasks-1's field is symmetric, so ours is too (masked)
