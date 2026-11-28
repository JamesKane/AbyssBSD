# refcheck: slider-graduated@keyboard-1

- Verdict: **FAIL**
- Date: 2026-11-28
- Reference: `keyboard-1`, crop 116,177,151,25
- Part: `slider`, state `value=0.8333,ticks=1,tickCount=7,graduated=1,limit=0`, size regular
- Method: the part rendered over black and over white (scene recipes), alpha recovered, and composited over a clean background taken from reference column(s) 110 at the same rows (the reference's pinstripe phase), then compared with the crop. (`part` over the reference crop counts translucent pixels twice; see refcheck/parts-controls.md.)
- Render: git `4bb81de+dirty`
- Size: 151×25
- Differing pixels: 2.25 %
- Bars: ΔE ≤ 2.0 fills, ≤ 3.0 gradients (OKLab ×100); geometry 0 px; regions ≥ 4 px over 48

## Failures

- geometry: row 6: edges moved (2→4, 111→112, 112→114, 127→128, 149→150, 150→147)
- geometry: row 6: edges missing in the render at [113, 128]
- content: 29 px differ in 119,14,7,11 (extra or missing)
- content: 18 px differ in 125,3,3,12 (extra or missing)
- content: 14 px differ in 112,1,4,6 (extra or missing)
- content: 10 px differ in 52,20,2,5 (extra or missing)

## Geometry

| Line | Paired (ref→render) | Missing | Extra |
|---|---|---|---|
| row 6 | 1→1 2→4 111→112 112→114 126→126 127→128 149→150 150→147 | [113, 128] | [] |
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

## Regions that differ

- 119,14,7,11: 29 px
- 125,3,3,12: 18 px
- 112,1,4,6: 14 px
- 52,20,2,5: 10 px

## Deviations (deliberate)

- knob shadow and end caps as recorded for slider@power-1
- track end caps: Jaguar ramps the graduated shading in over ~4 px at each end; ours keeps the plain end and switches at 4 px (up to 0x30 at x1-3 from either end)
- ticks: Jaguar floors each tick to a whole pixel (8 30 52 75 97 119 142); a stripes paint at a fractional period antialiases them (x52-53, 74-75, 96-97, 119-120). Needs a tick op or floor() in draw lists (engine)
