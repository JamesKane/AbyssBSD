# refcheck: slider-limit@power-1

- Verdict: **FAIL**
- Date: 2026-11-28
- Reference: `power-1`, crop 147,246,347,25
- Part: `slider`, state `value=0.1318,ticks=1,tickSpacing=22,graduated=1,limit=74.5`, size regular
- Method: the part rendered over black and over white (scene recipes), alpha recovered, and composited over a clean background taken from reference column(s) 141 at the same rows (the reference's pinstripe phase), then compared with the crop. (`part` over the reference crop counts translucent pixels twice; see refcheck/parts-controls.md.)
- Render: git `4bb81de+dirty`
- Size: 347×25
- Differing pixels: 0.62 %
- Bars: ΔE ≤ 2.0 fills, ≤ 3.0 gradients (OKLab ×100); geometry 0 px; regions ≥ 4 px over 48

## Failures

- geometry: row 6: edges moved (44→46, 59→58, 345→346, 346→343)
- geometry: row 6: edges missing in the render at [2, 46, 61]
- geometry: row 7: edges moved (44→46, 59→58)
- geometry: row 7: edges missing in the render at [4, 61]
- geometry: row 7: extra edges in the render at [343]
- geometry: column 40: edges moved (10→11)
- geometry: column 40: edges missing in the render at [11]
- content: 16 px differ in 44,3,3,12 (extra or missing)
- content: 14 px differ in 47,15,5,6 (extra or missing)
- content: 6 px differ in 58,2,2,4 (extra or missing)

## Geometry

| Line | Paired (ref→render) | Missing | Extra |
|---|---|---|---|
| row 6 | 1→1 44→46 59→58 345→346 346→343 | [2, 46, 61] | [] |
| row 7 | 1→1 44→46 59→58 74→74 75→75 346→346 | [4, 61] | [343] |
| column 150 | 4→4 5→5 6→6 11→11 | [] | [] |
| column 40 | 4→4 5→5 9→9 10→11 | [11] | [] |

## Colour

| Point | Reference | Render | ΔE |
|---|---|---|---|
| 150,4 | #535353 | #535353 | 0.00 |
| 150,5 | #737373 | #737373 | 0.00 |
| 150,6 | #939393 | #939393 | 0.00 |
| 150,7 | #a8a8a8 | #a8a8a8 | 0.00 |
| 150,8 | #b6b6b6 | #b6b6b6 | 0.00 |
| 150,9 | #c3c3c3 | #c3c3c3 | 0.00 |
| 150,10 | #cacaca | #cbcbcb | 0.31 |
| 40,6 | #737373 | #737373 | 0.00 |
| 40,7 | #737373 | #737373 | 0.00 |
| 40,8 | #737373 | #737373 | 0.00 |

## Regions that differ

- 44,3,3,12: 16 px
- 47,15,5,6: 14 px
- 58,2,2,4: 6 px

## Deviations (deliberate)

- knob shadow and end caps as recorded for slider@power-1
