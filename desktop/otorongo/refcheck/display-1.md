# refcheck: display-1

- Verdict: **PASS with accepted deviations**
- Date: 2026-11-28
- Reference: `display-1`
- Render: git `f05de9e+dirty`
- Size: 623×434
- Differing pixels: 0.01 %
- Bars: ΔE ≤ 2.0 fills, ≤ 3.0 gradients (OKLab ×100); geometry 0 px; regions ≥ 4 px over 48

## Accepted differences

Each lies inside a region the recipe accepts, citing the record whose deviations accept it.

- geometry: column 40: extra edge in the render at 397 — accepted: tab pane bottom-left corner ramp within 1-7 levels [tabs]

## Geometry

| Line | Paired (ref→render) | Missing | Extra |
|---|---|---|---|
| row 22 | 14→14 | [] | [] |
| row 78 |  | [] | [] |
| row 123 | 14→14 37→37 38→38 585→585 586→586 | [] | [] |
| row 250 | 14→14 37→37 38→38 68→68 69→69 248→248 263→263 264→264 277→277 278→278 279→279 284→284 285→285 286→286 291→291 292→292 293→293 585→585 586→586 | [] | [] |
| row 160 | 14→14 37→37 38→38 369→369 371→371 528→528 529→529 548→548 549→549 550→550 585→585 586→586 | [] | [] |
| column 300 | 1→1 22→22 23→23 78→78 79→79 94→94 95→95 113→113 114→114 120→120 121→121 122→122 123→123 124→124 125→125 221→221 222→222 392→392 393→393 397→397 | [] | [] |
| column 590 | 1→1 22→22 23→23 78→78 79→79 | [] | [] |
| column 40 | 1→1 22→22 23→23 78→78 79→79 117→117 118→118 120→120 121→121 122→122 123→123 124→124 125→125 392→392 393→393 | [] | [397] |
| column 150 | 1→1 22→22 23→23 78→78 79→79 117→117 118→118 120→120 121→121 122→122 123→123 124→124 125→125 174→174 175→175 194→194 357→357 392→392 393→393 397→397 | [] | [] |
| column 450 | 1→1 22→22 23→23 78→78 79→79 117→117 118→118 120→120 121→121 122→122 123→123 124→124 125→125 149→149 150→150 169→169 170→170 171→171 182→182 183→183 202→202 203→203 204→204 221→221 222→222 392→392 393→393 397→397 | [] | [] |

## Colour

| Point | Reference | Render | ΔE |
|---|---|---|---|
| 300,22 | #7f7f7f | #7f7f7f | 0.00 |
| 300,78 | #a3a3a3 | #a3a3a3 | 0.00 |
| 120,123 | #6c6c6c | #6c6c6c | 0.00 |
| 500,123 | #6c6c6c | #6c6c6c | 0.00 |
| 400,221 | #949494 | #949494 | 0.00 |
| 590,300 | #eeeeee | #eeeeee | 0.00 |
| 150,250 | #ffffff | #ffffff | 0.00 |

## Deviations (deliberate)

- masked: window shadow (the WindowServer draws it, Phase 2; WINDOWSERVER-AND-SHELL §5)
- masked: text runs (Noto Sans substitutes for Lucida Grande; baselines placed from the reference and checked on the overlay)
- masked: icons and the padlock (own artwork; refcheck/parts-icons.md)
- masked: traffic lights, pill and title-bar corner pixels (recorded part deviations: gadget.close-active.md, gadget.pill.md, window.titlebar-active.md)
- tab pane: bottom shadow rows and corner ramps within 1-7 levels, band edge column (tabs.md) (column 40, y397: c4 ca d3 e4 fb vs bd c6 d1 e2 fe)
