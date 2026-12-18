# refcheck: gadget.zoom-disabled

- Verdict: **FAIL**
- Date: 2026-11-28
- Reference: `menu-1`, crop 66,3,15,15
- Render: git `4bb81de+dirty`
- Size: 15×15
- Differing pixels: 0.00 %
- Bars: ΔE ≤ 2.0 fills, ≤ 3.0 gradients (OKLab ×100); geometry 0 px; regions ≥ 4 px over 48

## Failures

- colour: (7,5) #d6d6d6 vs #dedede, ΔE 2.45 > 2.0

## Geometry

| Line | Paired (ref→render) | Missing | Extra |
|---|---|---|---|
| row 7 | 1→1 2→2 13→13 14→14 | [] | [] |
| column 7 | 1→1 2→2 14→14 | [] | [] |

## Colour

| Point | Reference | Render | ΔE |
|---|---|---|---|
| 7,1 | #929292 | #949494 | 0.66 |
| 7,5 | #d6d6d6 | #dedede | 2.45 |
| 7,9 | #ececed | #f2f2f2 | 1.78 |
| 7,12 | #f0f0f0 | #eaeaea | 1.81 |

## Deviations (deliberate)

- procedural disabled drop: grey rim and pale body; geometry matches (13 x 14 px drop as in every window reference); body gradient measured from menu-1 x73; the dip under the gloss is 2.45 dE light at (7,5) after two passes
