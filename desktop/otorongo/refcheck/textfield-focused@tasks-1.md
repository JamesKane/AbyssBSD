# refcheck: textfield-focused@tasks-1

- Verdict: **PASS**
- Date: 2026-11-28
- Reference: `tasks-1`, crop 70,32,181,28
- Parts: `textfield` (focused) at 73,35,175,22, then `focusring` over the crop
- Method: the part rendered over black and over white (scene recipes), alpha recovered, and composited over a clean background taken from reference column(s) 258 at the same rows (the reference's pinstripe phase), then compared with the crop. (`part` over the reference crop counts translucent pixels twice; see refcheck/parts-controls.md.)
- Render: git `b940e11+dirty`
- Size: 181×28
- Differing pixels: 0.04 %
- Bars: ΔE ≤ 2.0 fills, ≤ 3.0 gradients (OKLab ×100); geometry 0 px; regions ≥ 4 px over 48

## Geometry

| Line | Paired (ref→render) | Missing | Extra |
|---|---|---|---|
| row 14 | 4→4 5→5 7→7 8→8 176→176 177→177 | [] | [] |
| column 30 | 2→2 3→3 4→4 5→5 23→23 24→24 | [] | [] |

## Colour

| Point | Reference | Render | ΔE |
|---|---|---|---|
| 0,14 | #cfdce7 | #d2dee8 | 0.68 |
| 1,14 | #b2cce3 | #b2cce2 | 0.14 |
| 2,14 | #93badc | #93badc | 0.00 |
| 3,14 | #9eb8cf | #9db7cd | 0.38 |
| 4,14 | #d1dee9 | #d0dde9 | 0.31 |
| 7,10 | #000000 | #000000 | 0.00 |
| 7,18 | #000000 | #000000 | 0.00 |
| 30,0 | #cfdce7 | #d2dee8 | 0.68 |
| 30,1 | #bad4eb | #bad4ea | 0.14 |
| 30,2 | #93badc | #93badc | 0.00 |
| 30,3 | #7d97ae | #7b95ab | 0.71 |
| 30,4 | #b0bdc8 | #afbcc8 | 0.32 |
| 30,23 | #dbe8f3 | #dbe8f4 | 0.14 |
| 30,24 | #aac4db | #aac4da | 0.14 |
| 30,25 | #97bee0 | #96bddf | 0.31 |
| 30,26 | #b2cce3 | #b2cce2 | 0.14 |
| 30,27 | #c9d6e1 | #c9d7e2 | 0.26 |

## Deviations (deliberate)

- the field (focused, empty) is drawn first at 73,35,175,22, then the focusring part over the halo bounds; the caret (column 7) is checked
