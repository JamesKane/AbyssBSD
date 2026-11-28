# refcheck: gadget.zoom-disabled

- Verdict: **FAIL**
- Date: 2026-11-28
- Reference: `menu-1`, crop 66,3,15,15
- Render: git `d5c3163+dirty`
- Size: 15×15
- Differing pixels: 4.00 %
- Bars: ΔE ≤ 2.0 fills, ≤ 3.0 gradients (OKLab ×100); geometry 0 px; regions ≥ 4 px over 48

## Failures

- colour: (7,5) #d6d6d6 vs #eaeaea, ΔE 6.10 > 2.0

## Colour

| Point | Reference | Render | ΔE |
|---|---|---|---|
| 7,1 | #929292 | #949494 | 0.66 |
| 7,5 | #d6d6d6 | #eaeaea | 6.10 |
| 7,9 | #ececed | #efefef | 0.89 |
| 7,12 | #f0f0f0 | #f0f0f0 | 0.00 |

## Deviations (deliberate)

- procedural disabled drop: grey rim and pale body; geometry matches
