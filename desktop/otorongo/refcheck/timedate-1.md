# refcheck: timedate-1

- Verdict: **FAIL**
- Date: 2026-11-28
- Reference: `timedate-1`
- Render: git `3b3cb69`
- Size: 623×530
- Differing pixels: 0.89 %
- Bars: ΔE ≤ 2.0 fills, ≤ 3.0 gradients (OKLab ×100); geometry 0 px; regions ≥ 4 px over 48

## Failures

- geometry: row 115: edges missing in the render at [39, 582]
- geometry: row 353: edges moved (582→580)
- geometry: row 422: edges moved (582→580)
- geometry: column 300: edges moved (348→349, 349→350, 446→445)
- geometry: column 300: edges missing in the render at [350, 448, 449]
- geometry: column 300: extra edges in the render at [360, 444]
- geometry: column 40: edges moved (446→445)
- geometry: column 40: edges missing in the render at [449]
- geometry: column 40: extra edges in the render at [444]
- geometry: column 420: edges moved (175→177, 446→445)
- geometry: column 420: edges missing in the render at [176, 448, 449]
- geometry: column 420: extra edges in the render at [156, 444]
- content: 869 px differ in 39,117,542,328 (extra or missing)
- content: 539 px differ in 41,446,539,1 (extra or missing)
- content: 236 px differ in 382,156,80,22 (extra or missing)
- content: 29 px differ in 97,90,2,20 (extra or missing)
- content: 26 px differ in 198,87,4,22 (extra or missing)
- content: 26 px differ in 288,87,4,22 (extra or missing)
- content: 26 px differ in 400,87,4,22 (extra or missing)
- content: 21 px differ in 520,90,2,19 (extra or missing)
- content: 10 px differ in 197,100,1,10 (extra or missing)
- content: 7 px differ in 38,110,2,6 (extra or missing)
- content: 4 px differ in 99,86,3,2 (extra or missing)
- content: 4 px differ in 194,86,3,2 (extra or missing)

## Geometry

| Line | Paired (ref→render) | Missing | Extra |
|---|---|---|---|
| row 22 | 14→14 | [] | [] |
| row 78 |  | [] | [] |
| row 115 | 14→14 38→38 581→581 | [39, 582] | [] |
| row 353 | 14→14 38→38 39→39 230→230 231→231 232→232 300→300 301→301 302→302 314→314 315→315 316→316 384→384 385→385 386→386 581→581 582→580 | [] | [] |
| row 422 | 14→14 38→38 39→39 234→234 235→235 236→236 378→378 379→379 380→380 581→581 582→580 | [] | [] |
| column 300 | 1→1 22→22 23→23 78→78 79→79 86→86 87→87 109→109 110→110 112→112 113→113 114→114 115→115 116→116 117→117 348→349 349→350 412→412 413→413 432→432 433→433 434→434 446→445 | [350, 448, 449] | [360, 444] |
| column 590 | 1→1 22→22 23→23 78→78 79→79 | [] | [] |
| column 40 | 1→1 22→22 23→23 78→78 79→79 109→109 110→110 112→112 113→113 114→114 115→115 116→116 117→117 446→445 | [449] | [444] |
| column 420 | 1→1 22→22 23→23 78→78 79→79 86→86 87→87 109→109 110→110 112→112 113→113 114→114 115→115 116→116 117→117 155→155 157→157 175→177 446→445 | [176, 448, 449] | [156, 444] |

## Colour

| Point | Reference | Render | ΔE |
|---|---|---|---|
| 300,22 | #7f7f7f | #7f7f7f | 0.00 |
| 300,78 | #a3a3a3 | #a3a3a3 | 0.00 |
| 120,115 | #6c6c6c | #6c6c6c | 0.00 |
| 500,115 | #6c6c6c | #6c6c6c | 0.00 |
| 300,140 | #f1f1f1 | #f1f1f1 | 0.00 |
| 590,300 | #eeeeee | #eeeeee | 0.00 |

## Regions that differ

- 39,117,542,328: 869 px
- 41,446,539,1: 539 px
- 382,156,80,22: 236 px
- 97,90,2,20: 29 px
- 198,87,4,22: 26 px
- 288,87,4,22: 26 px
- 400,87,4,22: 26 px
- 520,90,2,19: 21 px
- 197,100,1,10: 10 px
- 38,110,2,6: 7 px
- 99,86,3,2: 4 px
- 194,86,3,2: 4 px

## Deviations (deliberate)

- PART DEFECT tabpane: the right rim is drawn 1 px inside (render b4 at x580, reference x581, symmetric with the left at x38) and the bottom rim 1 px high with paler shadow rows (render y444-447 vs reference y446-449); the same 1 px shows in power-1 (row 121, column 590). Geometry kept as measured (x34..585, y109..448), not compensated
- tab junctions and the selected tab's corners: the tabs record's deviation (refcheck/tabs.md)
- PART GAP textfield: the time field (382,155,80,23) has a 2 px #555555 top and left bezel with white outside the bottom; our textfield draws the 1 px style verified on font-1. A square-bezel variant is needed (Phase 3, NSTextField bezelStyle)
- masked, no part (AppKit-level views, Phase 5): calendar (135,200,130,122), clock face with PM (350,190,150,142), month/year arrow buttons and their text, the ^ field marker
- masked: window shadow (WindowServer, Phase 2); traffic lights, pill, title bar corners (part deviations); all text including tab and button labels (substitute font; baselines from the reference ink, checked on the overlay); toolbar icons and padlock (own artwork)
