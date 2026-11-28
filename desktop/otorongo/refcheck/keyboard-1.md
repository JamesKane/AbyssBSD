# refcheck: keyboard-1

- Verdict: **FAIL**
- Date: 2026-11-28
- Reference: `keyboard-1`
- Render: git `c79ec37`
- Size: 623×568
- Differing pixels: 0.80 %
- Bars: ΔE ≤ 2.0 fills, ≤ 3.0 gradients (OKLab ×100); geometry 0 px; regions ≥ 4 px over 48

## Failures

- geometry: row 120: edges missing in the render at [34, 592]
- geometry: row 183: edges moved (33→34, 227→229, 243→241, 445→447, 461→459, 591→590)
- geometry: row 183: edges missing in the render at [34, 118, 228, 229, 244, 266, 311, 312, 358, 446, 447, 462, 506, 592]
- geometry: row 300: edges moved (592→590)
- geometry: column 300: edges missing in the render at [528, 529]
- geometry: column 300: extra edges in the render at [269, 523, 524]
- geometry: column 590: edges moved (116→117, 117→118, 118→119, 119→120, 120→121)
- geometry: column 590: edges missing in the render at [121, 122, 529]
- geometry: column 590: extra edges in the render at [523, 524]
- geometry: column 40: edges missing in the render at [528, 529]
- geometry: column 40: extra edges in the render at [523, 524]
- geometry: column 140: edges moved (183→186)
- geometry: column 140: edges missing in the render at [528, 529]
- geometry: column 140: extra edges in the render at [523, 524]
- geometry: column 311: edges missing in the render at [228, 528, 529]
- geometry: column 311: extra edges in the render at [147, 269, 523, 524]
- colour: (311,180) #878787 vs #eaeaea, ΔE 31.36 > 2.0
- colour: (590,300) #eaeaea vs #afafaf, ΔE 18.30 > 2.0
- colour: (140,183) #939393 vs #737373, ΔE 10.77 > 2.0
- content: 958 px differ in 34,122,557,402 (extra or missing)
- content: 555 px differ in 35,525,555,1 (extra or missing)
- content: 214 px differ in 120,184,108,2 (extra or missing)
- content: 171 px differ in 360,184,86,2 (extra or missing)
- content: 81 px differ in 311,147,1,81 (extra or missing)
- content: 80 px differ in 462,184,41,2 (extra or missing)
- content: 36 px differ in 244,184,19,2 (extra or missing)
- content: 29 px differ in 197,95,2,20 (extra or missing)
- content: 27 px differ in 270,92,5,22 (extra or missing)
- content: 21 px differ in 426,95,2,19 (extra or missing)
- content: 10 px differ in 270,105,1,10 (extra or missing)
- content: 10 px differ in 190,197,2,5 (extra or missing)
- content: 10 px differ in 257,197,2,5 (extra or missing)
- content: 10 px differ in 430,197,2,5 (extra or missing)
- content: 10 px differ in 497,197,2,5 (extra or missing)
- content: 5 px differ in 246,110,5,1 (extra or missing)
- content: 5 px differ in 264,182,2,4 (extra or missing)
- content: 5 px differ in 504,182,2,4 (extra or missing)
- content: 5 px differ in 449,193,3,3 (extra or missing)
- content: 5 px differ in 233,195,2,4 (extra or missing)
- content: 5 px differ in 451,195,2,4 (extra or missing)
- content: 4 px differ in 199,91,3,2 (extra or missing)
- content: 4 px differ in 267,91,3,2 (extra or missing)
- content: 4 px differ in 33,117,1,4 (extra or missing)
- content: 4 px differ in 459,179,2,3 (extra or missing)
- content: 4 px differ in 445,189,3,2 (extra or missing)
- content: 4 px differ in 231,194,3,2 (extra or missing)

## Geometry

| Line | Paired (ref→render) | Missing | Extra |
|---|---|---|---|
| row 22 | 14→14 | [] | [] |
| row 78 |  | [] | [] |
| row 120 | 14→14 33→33 591→591 | [34, 592] | [] |
| row 183 | 14→14 33→34 117→117 227→229 242→242 243→241 265→265 357→357 445→447 460→460 461→459 505→505 591→590 | [34, 118, 228, 229, 244, 266, 311, 312, 358, 446, 447, 462, 506, 592] | [] |
| row 300 | 14→14 33→33 34→34 591→591 592→590 | [] | [] |
| column 300 | 1→1 22→22 23→23 78→78 79→79 91→91 92→92 114→114 115→115 117→117 118→118 119→119 120→120 121→121 122→122 243→243 245→245 246→246 266→266 270→270 525→525 | [528, 529] | [269, 523, 524] |
| column 590 | 1→1 22→22 23→23 78→78 79→79 114→114 115→115 116→117 117→118 118→119 119→120 120→121 525→525 | [121, 122, 529] | [523, 524] |
| column 40 | 1→1 22→22 23→23 78→78 79→79 114→114 115→115 117→117 118→118 119→119 120→120 121→121 122→122 525→525 | [528, 529] | [523, 524] |
| column 140 | 1→1 22→22 23→23 78→78 79→79 114→114 115→115 117→117 118→118 119→119 120→120 121→121 122→122 181→181 182→182 183→186 188→188 525→525 | [528, 529] | [523, 524] |
| column 311 | 1→1 22→22 23→23 78→78 79→79 91→91 92→92 114→114 115→115 117→117 118→118 119→119 120→120 121→121 122→122 146→146 243→243 245→245 246→246 266→266 270→270 525→525 | [228, 528, 529] | [147, 269, 523, 524] |

## Colour

| Point | Reference | Render | ΔE |
|---|---|---|---|
| 300,22 | #7f7f7f | #7f7f7f | 0.00 |
| 300,78 | #a3a3a3 | #a3a3a3 | 0.00 |
| 120,120 | #6c6c6c | #6c6c6c | 0.00 |
| 500,120 | #6c6c6c | #6c6c6c | 0.00 |
| 311,180 | #878787 | #eaeaea | 31.36 |
| 590,300 | #eaeaea | #afafaf | 18.30 |
| 140,183 | #939393 | #737373 | 10.77 |
| 300,400 | #eaeaea | #eaeaea | 0.00 |

## Regions that differ

- 34,122,557,402: 958 px
- 35,525,555,1: 555 px
- 120,184,108,2: 214 px
- 360,184,86,2: 171 px
- 311,147,1,81: 81 px
- 462,184,41,2: 80 px
- 244,184,19,2: 36 px
- 197,95,2,20: 29 px
- 270,92,5,22: 27 px
- 426,95,2,19: 21 px
- 270,105,1,10: 10 px
- 190,197,2,5: 10 px
- 257,197,2,5: 10 px
- 430,197,2,5: 10 px
- 497,197,2,5: 10 px
- 246,110,5,1: 5 px
- 264,182,2,4: 5 px
- 504,182,2,4: 5 px
- 449,193,3,3: 5 px
- 233,195,2,4: 5 px
- 451,195,2,4: 5 px
- 199,91,3,2: 4 px
- 267,91,3,2: 4 px
- 33,117,1,4: 4 px
- 459,179,2,3: 4 px
- 445,189,3,2: 4 px
- 231,194,3,2: 4 px

## Deviations (deliberate)

- PART DEFECT tabpane: right rim 1 px inside (render x590 vs reference x591), the top band's right end 1 px low (column 590 rows 116-121), bottom rim 1 px high with paler shadow rows (reference y525-529): as in power-1, timedate-1, display-1
- PART GAP slider: Keyboard's short sliders have a graduated track (rows 181-187: #535353 #737373 #939393 #a8a8a8 #b6b6b6 #c3c3c3 #cacaca), Energy Saver's a flat #737373 track with a shadow; the slider part draws only the latter (rows 183-185 differ, ΔE 10.8 at 140,183). Knob edges ±1-2 px: the slider record's deviation
- PART GAP rule: the vertical separator (x311, y146-227, #878787-#949494) is not drawn: the rule part is horizontal only, and its colour is the window-body #b3b3b3, not the tab pane's
- PART GAP textfield: no selection highlight (#bfd8fa behind selected text); masked (228,247,167,19). The focus ring matches (222-226 within 1 level)
- ticks: seven ticks spread evenly over the track (22.17 px); passed as tickSpacing=22.1667, so tick antialiasing is soft; AppKit will pass the count
- masked: window shadow (WindowServer, Phase 2); traffic lights, pill, title bar corners (part deviations); all text (substitute font; baselines from the reference ink, checked on the overlay); toolbar icons (own artwork)
