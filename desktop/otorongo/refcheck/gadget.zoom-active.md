# refcheck: gadget.zoom-active

- Verdict: **FAIL**
- Date: 2026-11-28
- Reference: `filemanager-2`, crop 66,3,15,15
- Render: git `d5c3163+dirty`
- Size: 15×15
- Differing pixels: 17.33 %
- Bars: ΔE ≤ 2.0 fills, ≤ 3.0 gradients (OKLab ×100); geometry 0 px; regions ≥ 4 px over 48

## Failures

- colour: (7,1) #090909 vs #030d01, ΔE 3.81 > 2.0
- colour: (7,3) #e6eee6 vs #d7e0d3, ΔE 4.52 > 2.0
- colour: (7,7) #8dcd52 vs #98d85b, ΔE 3.35 > 2.0
- colour: (7,12) #d8fd9b vs #c1e983, ΔE 6.32 > 2.0
- colour: (2,7) #4d9a34 vs #588634, ΔE 5.91 > 2.0
- colour: (12,7) #4e9b34 vs #588634, ΔE 6.20 > 2.0
- colour: (4,9) #97dc59 vs #bdf781, ΔE 9.15 > 2.0
- content: 23 px differ in 1,8,13,6 (extra or missing)

## Colour

| Point | Reference | Render | ΔE |
|---|---|---|---|
| 7,1 | #090909 | #030d01 | 3.81 |
| 7,3 | #e6eee6 | #d7e0d3 | 4.52 |
| 7,5 | #6fae3a | #7ab147 | 1.97 |
| 7,7 | #8dcd52 | #98d85b | 3.35 |
| 7,10 | #c7ff89 | #c8f98b | 1.67 |
| 7,12 | #d8fd9b | #c1e983 | 6.32 |
| 2,7 | #4d9a34 | #588634 | 5.91 |
| 12,7 | #4e9b34 | #588634 | 6.20 |
| 4,9 | #97dc59 | #bdf781 | 9.15 |

## Regions that differ

- 1,8,13,6: 23 px

## Deviations (deliberate)

- procedural gel drop (rim, body gradient, edge darkening, top gloss, shadow): geometry matches (13 px drop, centres 22 px apart, window x 8 / y 3); rim within 4 dE, body within about 3-9 dE (the reference's horizontal falloff is steeper). Pixel-exact would mean tracing Apple's artwork, which REFERENCE-SCREENS §3 forbids
