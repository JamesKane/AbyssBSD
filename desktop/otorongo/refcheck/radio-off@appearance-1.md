# refcheck: radio-off@appearance-1

- Verdict: **PASS**
- Date: 2026-11-28
- Reference: `appearance-1`, crop 247,217,18,17
- Part: `radio`, state `normal`, size regular
- Method: the part rendered over black and over white (scene recipes), alpha recovered, and composited over a clean background taken from reference column(s) 240 at the same rows (the reference's pinstripe phase), then compared with the crop. (`part` over the reference crop counts translucent pixels twice; see refcheck/parts-controls.md.)
- Render: git `b940e11+dirty`
- Size: 18×17
- Differing pixels: 0.33 %
- Bars: ΔE ≤ 2.0 fills, ≤ 3.0 gradients (OKLab ×100); geometry 0 px; regions ≥ 4 px over 48

## Geometry

| Line | Paired (ref→render) | Missing | Extra |
|---|---|---|---|
| row 7 | 1→1 3→3 15→15 17→17 | [] | [] |
| column 9 | 1→1 14→14 15→15 16→16 | [] | [] |

## Colour

| Point | Reference | Render | ΔE |
|---|---|---|---|
| 9,1 | #fafafa | #f8f8f8 | 0.60 |
| 9,2 | #ffffff | #ffffff | 0.00 |
| 9,5 | #f0f0f0 | #efefef | 0.30 |
| 9,7 | #e9e9e9 | #ececec | 0.91 |
| 9,10 | #fefefe | #fefefe | 0.00 |
| 9,12 | #ffffff | #ffffff | 0.00 |
| 9,15 | #c3c3c3 | #c3c3c3 | 0.00 |
| 9,16 | #fcfcfc | #fcfcfc | 0.00 |
| 3,7 (gradient) | #d6d6d6 | #d7d7d7 | 0.31 |
| 14,7 (gradient) | #d9d9d9 | #d7d7d7 | 0.61 |

## Deviations (deliberate)

- rows 1 and 13 next to the rim: gradient stops compensate for the rim's anti-aliasing spill
- middle-row rim anti-aliasing (row 8 of the crop, appearance-1 y225): Jaguar's rim covers frame x2/x15 almost fully (#b0/#ac) with lighter halo columns x1/x16 (#d1); ours, a 1-px stroke on an r 7 circle, splits the rim over x1-x2 (#c6 #b6) and x15-x16 (#b6 #c7), 6-11 levels. The same limit as radio-on. A 13×14 ellipse rim (as radio-on uses) put the rim on the right columns there but broke the crop's row-7 edges (2.61 % differing against 0.33 %), so the circle stays
