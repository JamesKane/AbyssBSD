# refcheck: gadget.minimize-active

- Verdict: **FAIL**
- Date: 2026-11-28
- Reference: `filemanager-2`, crop 44,3,15,15
- Render: git `d5c3163+dirty`
- Size: 15×15
- Differing pixels: 26.22 %
- Bars: ΔE ≤ 2.0 fills, ≤ 3.0 gradients (OKLab ×100); geometry 0 px; regions ≥ 4 px over 48

## Failures

- colour: (7,1) #2d0909 vs #190b01, ΔE 5.46 > 2.0
- colour: (7,3) #f6ebe6 vs #e9ded2, ΔE 4.23 > 2.0
- colour: (7,7) #f8bf4d vs #f4c954, ΔE 2.38 > 2.0
- colour: (7,12) #fdfd95 vs #e9e97d, ΔE 6.05 > 2.0
- colour: (2,7) #da8a34 vs #a37c30, ΔE 10.45 > 2.0
- colour: (12,7) #db8b34 vs #a27b30, ΔE 11.00 > 2.0
- colour: (4,9) #fecc53 vs #feed7a, ΔE 7.89 > 2.0
- content: 49 px differ in 1,3,13,11 (extra or missing)
- content: 5 px differ in 3,1,3,3 (extra or missing)
- content: 5 px differ in 9,1,3,3 (extra or missing)

## Colour

| Point | Reference | Render | ΔE |
|---|---|---|---|
| 7,1 | #2d0909 | #190b01 | 5.46 |
| 7,3 | #f6ebe6 | #e9ded2 | 4.23 |
| 7,5 | #e1a034 | #dfa343 | 1.05 |
| 7,7 | #f8bf4d | #f4c954 | 2.38 |
| 7,10 | #fffa82 | #fdf385 | 1.94 |
| 7,12 | #fdfd95 | #e9e97d | 6.05 |
| 2,7 | #da8a34 | #a37c30 | 10.45 |
| 12,7 | #db8b34 | #a27b30 | 11.00 |
| 4,9 | #fecc53 | #feed7a | 7.89 |

## Regions that differ

- 1,3,13,11: 49 px
- 3,1,3,3: 5 px
- 9,1,3,3: 5 px

## Deviations (deliberate)

- procedural gel drop (rim, body gradient, edge darkening, top gloss, shadow): geometry matches (13 px drop, centres 22 px apart, window x 8 / y 3); rim within 4 dE, body within about 3-9 dE (the reference's horizontal falloff is steeper). Pixel-exact would mean tracing Apple's artwork, which REFERENCE-SCREENS §3 forbids
