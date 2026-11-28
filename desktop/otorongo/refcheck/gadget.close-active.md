# refcheck: gadget.close-active

- Verdict: **FAIL**
- Date: 2026-11-28
- Reference: `filemanager-2`, crop 22,3,15,15
- Render: git `d5c3163+dirty`
- Size: 15×15
- Differing pixels: 18.22 %
- Bars: ΔE ≤ 2.0 fills, ≤ 3.0 gradients (OKLab ×100); geometry 0 px; regions ≥ 4 px over 48

## Failures

- colour: (7,1) #090909 vs #150301, ΔE 3.93 > 2.0
- colour: (7,3) #f3e6e6 vs #e6d5d4, ΔE 4.90 > 2.0
- colour: (7,5) #c4554a vs #d0655a, ΔE 4.42 > 2.0
- colour: (7,7) #e47264 vs #ec7b6f, ΔE 2.68 > 2.0
- colour: (7,12) #fdbcaf vs #e9a597, ΔE 6.82 > 2.0
- colour: (2,7) #b83434 vs #97463d, ΔE 6.56 > 2.0
- colour: (12,7) #b93434 vs #96453d, ΔE 6.87 > 2.0
- colour: (4,9) #f47a6d vs #fea194, ΔE 9.10 > 2.0
- content: 31 px differ in 1,4,13,10 (extra or missing)

## Colour

| Point | Reference | Render | ΔE |
|---|---|---|---|
| 7,1 | #090909 | #150301 | 3.93 |
| 7,3 | #f3e6e6 | #e6d5d4 | 4.90 |
| 7,5 | #c4554a | #d0655a | 4.42 |
| 7,7 | #e47264 | #ec7b6f | 2.68 |
| 7,10 | #ffa89c | #fdab9e | 0.71 |
| 7,12 | #fdbcaf | #e9a597 | 6.82 |
| 2,7 | #b83434 | #97463d | 6.56 |
| 12,7 | #b93434 | #96453d | 6.87 |
| 4,9 | #f47a6d | #fea194 | 9.10 |

## Regions that differ

- 1,4,13,10: 31 px

## Deviations (deliberate)

- procedural gel drop (rim, body gradient, edge darkening, top gloss, shadow): geometry matches (13 px drop, centres 22 px apart, window x 8 / y 3); rim within 4 dE, body within about 3-9 dE (the reference's horizontal falloff is steeper). Pixel-exact would mean tracing Apple's artwork, which REFERENCE-SCREENS §3 forbids
