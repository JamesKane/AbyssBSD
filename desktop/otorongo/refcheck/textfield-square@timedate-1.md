# refcheck: textfield-square@timedate-1

- Verdict: **PASS**
- Date: 2026-11-28
- Reference: `timedate-1`, crop 382,155,80,22
- Part: `textfield.square`, state `normal`, size regular, label "16 : 21 : 00"
- Method: the part rendered over black and over white (scene recipes), alpha recovered, and composited over a clean background taken from reference column(s) 375 at the same rows (the reference's pinstripe phase), then compared with the crop. (`part` over the reference crop counts translucent pixels twice; see refcheck/parts-controls.md.)
- Render: git `4bb81de+dirty`
- Size: 80×22
- Differing pixels: 0.00 %
- Bars: ΔE ≤ 2.0 fills, ≤ 3.0 gradients (OKLab ×100); geometry 0 px; regions ≥ 4 px over 48

## Geometry

| Line | Paired (ref→render) | Missing | Extra |
|---|---|---|---|
| row 1 | 79→79 | [] | [] |
| row 10 | 2→2 78→78 79→79 | [] | [] |
| row 20 | 1→1 79→79 | [] | [] |
| column 0 | 21→21 | [] | [] |
| column 1 | 20→20 21→21 | [] | [] |
| column 40 | 20→20 21→21 | [] | [] |
| column 78 | 2→2 21→21 | [] | [] |
| column 79 | 1→1 | [] | [] |

## Colour

| Point | Reference | Render | ΔE |
|---|---|---|---|
| 40,0 | #555555 | #555555 | 0.00 |
| 40,1 | #555555 | #555555 | 0.00 |
| 0,10 | #555555 | #555555 | 0.00 |
| 1,10 | #555555 | #555555 | 0.00 |
| 78,10 | #aaaaaa | #aaaaaa | 0.00 |
| 79,10 | #ffffff | #ffffff | 0.00 |
| 40,20 | #aaaaaa | #aaaaaa | 0.00 |
| 40,21 | #ffffff | #ffffff | 0.00 |
| 40,10 | #ffffff | #000000 | 100.00 |

## Deviations (deliberate)

- font: Noto Sans substitutes for Lucida Grande (label masked)
