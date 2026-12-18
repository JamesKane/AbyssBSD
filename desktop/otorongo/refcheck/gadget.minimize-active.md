# refcheck: gadget.minimize-active

- Verdict: **FAIL**
- Date: 2026-11-28
- Reference: `filemanager-2`, crop 44,3,15,15
- Render: git `4bb81de+dirty`
- Size: 15×15
- Differing pixels: 30.22 %
- Bars: ΔE ≤ 2.0 fills, ≤ 3.0 gradients (OKLab ×100); geometry 0 px; regions ≥ 4 px over 48

## Failures

- geometry: row 7: extra edges in the render at [3, 4, 11, 12]
- geometry: column 7: edges moved (3→4, 4→5)
- geometry: column 7: edges missing in the render at [5]
- geometry: column 7: extra edges in the render at [13]
- colour: (7,1) #2d0909 vs #190b01, ΔE 5.46 > 2.0
- colour: (7,3) #f6ebe6 vs #e8ddd2, ΔE 4.48 > 2.0
- colour: (7,5) #e1a034 vs #ce963f, ΔE 4.34 > 2.0
- colour: (7,10) #fffa82 vs #feef7e, ΔE 2.72 > 2.0
- colour: (2,7) #da8a34 vs #9c7429, ΔE 12.65 > 2.0
- colour: (12,7) #db8b34 vs #9c7328, ΔE 13.09 > 2.0
- colour: (4,9) #fecc53 vs #fee974, ΔE 6.92 > 2.0
- content: 68 px differ in 1,1,13,14 (extra or missing)

## Geometry

| Line | Paired (ref→render) | Missing | Extra |
|---|---|---|---|
| row 7 | 1→1 2→2 13→13 14→14 | [] | [3, 4, 11, 12] |
| column 7 | 1→1 2→2 3→4 4→5 14→14 | [5] | [13] |

## Colour

| Point | Reference | Render | ΔE |
|---|---|---|---|
| 7,1 | #2d0909 | #190b01 | 5.46 |
| 7,3 | #f6ebe6 | #e8ddd2 | 4.48 |
| 7,5 | #e1a034 | #ce963f | 4.34 |
| 7,7 | #f8bf4d | #f0be49 | 1.37 |
| 7,10 | #fffa82 | #feef7e | 2.72 |
| 7,12 | #fdfd95 | #fdfb91 | 0.54 |
| 2,7 | #da8a34 | #9c7429 | 12.65 |
| 12,7 | #db8b34 | #9c7328 | 13.09 |
| 4,9 | #fecc53 | #fee974 | 6.92 |

## Regions that differ

- 1,1,13,14: 68 px

## Deviations (deliberate)

- procedural gel drop (rim, body gradient, edge darkening, top gloss, shadow): geometry matches the references (13 px wide x 14 px tall drop: rim x23-35, y4-17 in every window reference; centres 22 px apart; window x 8 / y 3; shadow rows y18-21 within 1-7 levels); rim within 4 dE, body within about 3-9 dE (the reference's horizontal falloff is steeper). Pixel-exact would mean tracing Apple's artwork, which REFERENCE-SCREENS §3 forbids
