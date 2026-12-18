# refcheck: gadget.zoom-active

- Verdict: **FAIL**
- Date: 2026-11-28
- Reference: `filemanager-2`, crop 66,3,15,15
- Render: git `4bb81de+dirty`
- Size: 15×15
- Differing pixels: 19.11 %
- Bars: ΔE ≤ 2.0 fills, ≤ 3.0 gradients (OKLab ×100); geometry 0 px; regions ≥ 4 px over 48

## Failures

- geometry: row 7: extra edges in the render at [3, 4, 11, 12]
- geometry: column 7: edges moved (3→4, 4→5)
- geometry: column 7: edges missing in the render at [5]
- colour: (7,1) #090909 vs #030d01, ΔE 3.81 > 2.0
- colour: (7,3) #e6eee6 vs #d6dfd2, ΔE 4.82 > 2.0
- colour: (7,5) #6fae3a vs #6fa344, ΔE 3.52 > 2.0
- colour: (7,10) #c7ff89 vs #c1f884, ΔE 2.01 > 2.0
- colour: (2,7) #4d9a34 vs #507f2c, ΔE 7.88 > 2.0
- colour: (12,7) #4e9b34 vs #507f2c, ΔE 8.19 > 2.0
- colour: (4,9) #97dc59 vs #b7f57b, ΔE 8.15 > 2.0
- content: 27 px differ in 1,8,13,7 (extra or missing)

## Geometry

| Line | Paired (ref→render) | Missing | Extra |
|---|---|---|---|
| row 7 | 1→1 2→2 13→13 14→14 | [] | [3, 4, 11, 12] |
| column 7 | 1→1 2→2 3→4 4→5 13→13 14→14 | [5] | [] |

## Colour

| Point | Reference | Render | ΔE |
|---|---|---|---|
| 7,1 | #090909 | #030d01 | 3.81 |
| 7,3 | #e6eee6 | #d6dfd2 | 4.82 |
| 7,5 | #6fae3a | #6fa344 | 3.52 |
| 7,7 | #8dcd52 | #8dce50 | 0.37 |
| 7,10 | #c7ff89 | #c1f884 | 2.01 |
| 7,12 | #d8fd9b | #d4fc97 | 0.73 |
| 2,7 | #4d9a34 | #507f2c | 7.88 |
| 12,7 | #4e9b34 | #507f2c | 8.19 |
| 4,9 | #97dc59 | #b7f57b | 8.15 |

## Regions that differ

- 1,8,13,7: 27 px

## Deviations (deliberate)

- procedural gel drop (rim, body gradient, edge darkening, top gloss, shadow): geometry matches the references (13 px wide x 14 px tall drop: rim x23-35, y4-17 in every window reference; centres 22 px apart; window x 8 / y 3; shadow rows y18-21 within 1-7 levels); rim within 4 dE, body within about 3-9 dE (the reference's horizontal falloff is steeper). Pixel-exact would mean tracing Apple's artwork, which REFERENCE-SCREENS §3 forbids
