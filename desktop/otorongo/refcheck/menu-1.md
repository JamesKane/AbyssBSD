# refcheck: menu-1

- Verdict: **PASS**
- Date: 2026-11-28
- Reference: `menu-1`
- Render: git `f05de9e+dirty`
- Size: 623×496
- Differing pixels: 0.00 %
- Bars: ΔE ≤ 2.0 fills, ≤ 3.0 gradients (OKLab ×100); geometry 0 px; regions ≥ 4 px over 48

## Geometry

| Line | Paired (ref→render) | Missing | Extra |
|---|---|---|---|
| row 22 | 14→14 | [] | [] |
| row 175 | 14→14 29→29 594→594 | [] | [] |
| row 271 | 14→14 29→29 594→594 | [] | [] |
| row 367 | 14→14 29→29 594→594 | [] | [] |
| column 300 | 1→1 22→22 23→23 78→78 79→79 175→175 176→176 271→271 272→272 367→367 368→368 | [] | [] |
| column 590 | 1→1 22→22 23→23 78→78 79→79 175→175 176→176 271→271 272→272 367→367 368→368 | [] | [] |
| column 16 | 22→22 23→23 78→78 79→79 | [] | [] |

## Colour

| Point | Reference | Render | ΔE |
|---|---|---|---|
| 300,22 | #7f7f7f | #7f7f7f | 0.00 |
| 300,78 | #a3a3a3 | #a3a3a3 | 0.00 |
| 300,175 | #b3b3b3 | #b3b3b3 | 0.00 |
| 300,271 | #b3b3b3 | #b3b3b3 | 0.00 |
| 590,367 | #b3b3b3 | #b3b3b3 | 0.00 |
| 16,100 | #eeeeee | #eeeeee | 0.00 |
| 17,100 | #eeeeee | #eeeeee | 0.00 |
| 18,100 | #eeeeee | #eeeeee | 0.00 |
| 19,100 | #eeeeee | #eeeeee | 0.00 |
| 300,175 | #b3b3b3 | #b3b3b3 | 0.00 |
| 100,78 | #a3a3a3 | #a3a3a3 | 0.00 |
| 400,78 | #a3a3a3 | #a3a3a3 | 0.00 |
| 600,78 | #a3a3a3 | #a3a3a3 | 0.00 |
| 100,23 | #fafafa | #fafafa | 0.00 |
| 400,50 | #e9e9e9 | #e9e9e9 | 0.00 |

## Deviations (deliberate)

- masked: window shadow (the WindowServer draws it, Phase 2; WINDOWSERVER-AND-SHELL §5)
- masked: text runs (Noto Sans substitutes for Lucida Grande; baselines placed from the reference and checked on the overlay)
- masked: icons and the padlock (own artwork; refcheck/parts-icons.md)
- masked: traffic lights, pill and title-bar corner pixels (recorded part deviations: gadget.close-active.md, gadget.pill.md, window.titlebar-active.md)
