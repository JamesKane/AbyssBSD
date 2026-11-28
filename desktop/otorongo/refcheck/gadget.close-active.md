# refcheck: gadget.close-active

- Verdict: **FAIL**
- Date: 2026-11-28
- Reference: `filemanager-2`, crop 22,3,15,15
- Render: git `4bb81de`
- Size: 15×15
- Differing pixels: 24.44 %
- Bars: ΔE ≤ 2.0 fills, ≤ 3.0 gradients (OKLab ×100); geometry 0 px; regions ≥ 4 px over 48

## Failures

- geometry: row 7: extra edges in the render at [3, 4, 11, 12]
- geometry: column 7: edges moved (3→4, 4→5)
- geometry: column 7: edges missing in the render at [5, 7]
- colour: (7,1) #090909 vs #150301, ΔE 3.93 > 2.0
- colour: (7,3) #f3e6e6 vs #e5d4d3, ΔE 5.20 > 2.0
- colour: (2,7) #b83434 vs #903e35, ΔE 7.81 > 2.0
- colour: (12,7) #b93434 vs #8f3d35, ΔE 8.21 > 2.0
- colour: (4,9) #f47a6d vs #fe9a8d, ΔE 7.53 > 2.0
- content: 47 px differ in 1,3,13,12 (extra or missing)

## Geometry

| Line | Paired (ref→render) | Missing | Extra |
|---|---|---|---|
| row 7 | 1→1 2→2 13→13 14→14 | [] | [3, 4, 11, 12] |
| column 7 | 1→1 2→2 3→4 4→5 13→13 14→14 | [5, 7] | [] |

## Colour

| Point | Reference | Render | ΔE |
|---|---|---|---|
| 7,1 | #090909 | #150301 | 3.93 |
| 7,3 | #f3e6e6 | #e5d4d3 | 5.20 |
| 7,5 | #c4554a | #bd5c52 | 1.77 |
| 7,7 | #e47264 | #e57164 | 0.26 |
| 7,10 | #ffa89c | #fea497 | 1.00 |
| 7,12 | #fdbcaf | #fdb8ab | 0.95 |
| 2,7 | #b83434 | #903e35 | 7.81 |
| 12,7 | #b93434 | #8f3d35 | 8.21 |
| 4,9 | #f47a6d | #fe9a8d | 7.53 |

## Regions that differ

- 1,3,13,12: 47 px

## Deviations (deliberate)

- procedural gel drop (rim, body gradient, edge darkening, top gloss, shadow): geometry matches the references (13 px wide x 14 px tall drop: rim x23-35, y4-17 in every window reference; centres 22 px apart; window x 8 / y 3; shadow rows y18-21 within 1-7 levels); rim within 4 dE, body within about 3-9 dE (the reference's horizontal falloff is steeper). Pixel-exact would mean tracing Apple's artwork, which REFERENCE-SCREENS §3 forbids
