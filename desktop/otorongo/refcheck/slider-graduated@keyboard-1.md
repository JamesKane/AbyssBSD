# refcheck: slider-graduated@keyboard-1

- Verdict: **FAIL**
- Date: 2026-11-28
- Reference: `keyboard-1`, crop 116,177,151,25
- Part: `slider`, state `value=0.8333,ticks=1,tickCount=7,graduated=1,limit=0`, size regular
- Method: the part rendered over black and over white (scene recipes), alpha recovered, and composited over a clean background taken from reference column(s) 110 at the same rows (the reference's pinstripe phase), then compared with the crop. (`part` over the reference crop counts translucent pixels twice; see refcheck/parts-controls.md.)
- Render: git `cbf6c61+dirty`
- Size: 151×25
- Differing pixels: 1.77 %
- Bars: ΔE ≤ 2.0 fills, ≤ 3.0 gradients (OKLab ×100); geometry 0 px; regions ≥ 4 px over 48

## Failures

- geometry: row 6: edges moved (2→4, 111→112, 112→114, 127→128, 149→150, 150→147)
- geometry: row 6: edges missing in the render at [113, 128]
- colour: (119,22) #808080 vs #7a7a7a, ΔE 2.04 > 2.0
- content: 21 px differ in 119,14,7,7 (extra or missing)
- content: 18 px differ in 125,3,3,12 (extra or missing)
- content: 14 px differ in 112,1,4,6 (extra or missing)

## Geometry

| Line | Paired (ref→render) | Missing | Extra |
|---|---|---|---|
| row 6 | 1→1 2→4 111→112 112→114 126→126 127→128 149→150 150→147 | [113, 128] | [] |
| row 22 | 8→8 9→9 30→30 31→31 52→52 53→53 75→75 76→76 97→97 98→98 119→119 120→120 142→142 143→143 | [] | [] |
| column 34 | 4→4 5→5 6→6 11→11 | [] | [] |
| column 60 | 4→4 5→5 6→6 11→11 | [] | [] |

## Colour

| Point | Reference | Render | ΔE |
|---|---|---|---|
| 34,4 | #535353 | #535353 | 0.00 |
| 34,5 | #737373 | #737373 | 0.00 |
| 34,6 | #939393 | #939393 | 0.00 |
| 34,7 | #a8a8a8 | #a8a8a8 | 0.00 |
| 34,8 | #b6b6b6 | #b6b6b6 | 0.00 |
| 34,9 | #c3c3c3 | #c3c3c3 | 0.00 |
| 34,10 | #cacaca | #cbcbcb | 0.31 |
| 60,6 (gradient) | #939393 | #939393 | 0.00 |
| 60,8 (gradient) | #b6b6b6 | #b6b6b6 | 0.00 |
| 8,22 | #808080 | #808080 | 0.00 |
| 30,22 | #808080 | #808080 | 0.00 |
| 52,22 | #808080 | #808080 | 0.00 |
| 75,22 | #808080 | #808080 | 0.00 |
| 97,22 | #808080 | #808080 | 0.00 |
| 119,22 | #808080 | #7a7a7a | 2.04 |
| 142,22 | #808080 | #808080 | 0.00 |

## Regions that differ

- 119,14,7,7: 21 px
- 125,3,3,12: 18 px
- 112,1,4,6: 14 px

## Deviations (deliberate)

- knob shadow and end caps as recorded for slider@power-1
- track end caps: Jaguar ramps the graduated shading in over ~4 px at each end; ours keeps the plain end and switches at 4 px (up to 0x30 at x1-3 from either end)
