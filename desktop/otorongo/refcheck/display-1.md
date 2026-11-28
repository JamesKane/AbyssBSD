# refcheck: display-1

- Verdict: **FAIL**
- Date: 2026-11-28
- Reference: `display-1`
- Render: git `3b3cb69`
- Size: 623×434
- Differing pixels: 0.76 %
- Bars: ΔE ≤ 2.0 fills, ≤ 3.0 gradients (OKLab ×100); geometry 0 px; regions ≥ 4 px over 48

## Failures

- geometry: row 123: edges missing in the render at [38, 586]
- geometry: row 250: edges moved (586→584)
- geometry: row 160: edges moved (586→584)
- geometry: column 300: edges moved (392→391)
- geometry: column 300: edges missing in the render at [397]
- geometry: column 300: extra edges in the render at [390]
- geometry: column 40: edges moved (392→391)
- geometry: column 40: extra edges in the render at [390]
- geometry: column 150: edges moved (392→391)
- geometry: column 150: edges missing in the render at [397]
- geometry: column 150: extra edges in the render at [390]
- geometry: column 450: edges moved (392→391)
- geometry: column 450: edges missing in the render at [397]
- geometry: column 450: extra edges in the render at [390]
- colour: (400,221) #949494 vs #b3b3b3, ΔE 10.02 > 2.0
- content: 812 px differ in 38,125,547,266 (extra or missing)
- content: 544 px differ in 40,392,544,1 (extra or missing)
- content: 29 px differ in 247,98,2,20 (extra or missing)
- content: 26 px differ in 317,95,4,22 (extra or missing)
- content: 21 px differ in 374,98,2,19 (extra or missing)
- content: 10 px differ in 316,108,1,10 (extra or missing)
- content: 7 px differ in 37,118,2,6 (extra or missing)
- content: 4 px differ in 249,94,3,2 (extra or missing)
- content: 4 px differ in 313,94,3,2 (extra or missing)

## Geometry

| Line | Paired (ref→render) | Missing | Extra |
|---|---|---|---|
| row 22 | 14→14 | [] | [] |
| row 78 |  | [] | [] |
| row 123 | 14→14 37→37 585→585 | [38, 586] | [] |
| row 250 | 14→14 37→37 38→38 68→68 69→69 248→248 263→263 264→264 277→277 278→278 279→279 284→284 285→285 286→286 291→291 292→292 293→293 585→585 586→584 | [] | [] |
| row 160 | 14→14 37→37 38→38 369→369 371→371 528→528 529→529 548→548 549→549 550→550 585→585 586→584 | [] | [] |
| column 300 | 1→1 22→22 23→23 78→78 79→79 94→94 95→95 113→113 114→114 120→120 121→121 122→122 123→123 124→124 125→125 221→221 222→222 392→391 393→393 | [397] | [390] |
| column 590 | 1→1 22→22 23→23 78→78 79→79 | [] | [] |
| column 40 | 1→1 22→22 23→23 78→78 79→79 117→117 118→118 120→120 121→121 122→122 123→123 124→124 125→125 392→391 393→393 | [] | [390] |
| column 150 | 1→1 22→22 23→23 78→78 79→79 117→117 118→118 120→120 121→121 122→122 123→123 124→124 125→125 174→174 175→175 194→194 357→357 392→391 393→393 | [397] | [390] |
| column 450 | 1→1 22→22 23→23 78→78 79→79 117→117 118→118 120→120 121→121 122→122 123→123 124→124 125→125 149→149 150→150 169→169 170→170 171→171 182→182 183→183 202→202 203→203 204→204 221→221 222→222 392→391 393→393 | [397] | [390] |

## Colour

| Point | Reference | Render | ΔE |
|---|---|---|---|
| 300,22 | #7f7f7f | #7f7f7f | 0.00 |
| 300,78 | #a3a3a3 | #a3a3a3 | 0.00 |
| 120,123 | #6c6c6c | #6c6c6c | 0.00 |
| 500,123 | #6c6c6c | #6c6c6c | 0.00 |
| 400,221 | #949494 | #b3b3b3 | 10.02 |
| 590,300 | #eeeeee | #eeeeee | 0.00 |
| 150,250 | #ffffff | #ffffff | 0.00 |

## Regions that differ

- 38,125,547,266: 812 px
- 40,392,544,1: 544 px
- 247,98,2,20: 29 px
- 317,95,4,22: 26 px
- 374,98,2,19: 21 px
- 316,108,1,10: 10 px
- 37,118,2,6: 7 px
- 249,94,3,2: 4 px
- 313,94,3,2: 4 px

## Deviations (deliberate)

- PART DEFECT tabpane: right rim 1 px inside (render b4 at x584, reference x585 = rect right - 4, symmetric with the left at x37), bottom rim 1 px high (y391 vs y392) with a paler shadow (reference y393-397), and a slightly different shadow under the top band (rows 125-126): the 812 + 544 px blocks; as in power-1 and timedate-1
- PART GAP rule: the separator inside a tab pane is #949494 (x275-553, y221); the rule part draws the window-body #b3b3b3 (menu-1). A tab-pane rule colour is needed
- PART DEFECT popup disabled: the label is drawn black; Jaguar dims it (reference '85 Hertz' has no ink darker than 110). The popup-disabled record masked its text, so this was not seen at part level
- tab junctions and selected-tab corners: the tabs record's deviation (refcheck/tabs.md)
- masked: window shadow (WindowServer, Phase 2); traffic lights, pill, title bar corners (part deviations); all text including tab, list, pop-up and checkbox labels (substitute font; baselines from the reference ink, checked on the overlay); toolbar icons (own artwork)
