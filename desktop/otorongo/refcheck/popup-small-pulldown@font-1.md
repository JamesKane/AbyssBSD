# refcheck: popup-small-pulldown@font-1

- Verdict: **PASS**
- Date: 2026-11-28
- Reference: `font-1`, crop 94,194,125,20
- Part: `popup`, state `pulldown=1,popup=0`, size small
- Method: the part rendered over black and over white (scene recipes), alpha recovered, and composited over a clean background taken from reference column(s) 90 at the same rows (the reference's pinstripe phase), then compared with the crop. (`part` over the reference crop counts translucent pixels twice; see refcheck/parts-controls.md.)
- Render: git `5ae40a2+dirty`
- Size: 125×20
- Differing pixels: 0.90 %
- Bars: ΔE ≤ 2.0 fills, ≤ 3.0 gradients (OKLab ×100); geometry 0 px; regions ≥ 4 px over 48

## Geometry

| Line | Paired (ref→render) | Missing | Extra |
|---|---|---|---|
| row 3 | 1→1 2→2 3→3 106→106 107→107 122→122 124→124 | [] | [] |
| column 60 | 1→1 17→17 18→18 19→19 | [] | [] |
| column 105 | 1→1 17→17 18→18 19→19 | [] | [] |

## Colour

| Point | Reference | Render | ΔE |
|---|---|---|---|
| 60,1 | #fcfcfc | #fcfcfc | 0.00 |
| 60,4 | #eeeeee | #eeeeee | 0.00 |
| 60,8 | #e1e1e1 | #e1e1e1 | 0.00 |
| 60,12 | #f1f1f1 | #f1f1f1 | 0.00 |
| 60,16 | #ffffff | #ffffff | 0.00 |
| 60,17 | #4e4e4e | #4e4e4e | 0.00 |
| 60,18 | #c6c6c6 | #c4c4c4 | 0.62 |
| 111,2 | #bdd3ef | #bdd3ef | 0.00 |
| 111,8 | #64a8f2 | #64a8f2 | 0.00 |
| 111,14 | #a9e6ff | #a9e6ff | 0.00 |
| 0,9 | #c0c0c0 | #bdbdbd | 0.94 |
| 2,9 (gradient) | #dbdbdb | #d5d5d5 | 1.84 |
| 122,9 (gradient) | #438cde | #4387dc | 1.35 |

## Deviations (deliberate)

- title ("Extras…") masked: content
- pull-down arrow: Jaguar's is a hinted 7×4 bitmap; ours a vector triangle of the same box, so the arrow rows (6-9) pair edges 1 px apart; the cap's right shading starts ~1 px earlier
- small pop-up with the up/down pair (not a pull-down) has no 10.2 reference
