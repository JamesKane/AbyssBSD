# refcheck: power-1

- Verdict: **FAIL**
- Date: 2026-11-28
- Reference: `power-1`
- Render: git `3b3cb69`
- Size: 623×460
- Differing pixels: 0.41 %
- Bars: ΔE ≤ 2.0 fills, ≤ 3.0 gradients (OKLab ×100); geometry 0 px; regions ≥ 4 px over 48

## Failures

- geometry: row 121: edges moved (590→591)
- geometry: row 121: edges missing in the render at [34, 591]
- geometry: row 174: edges moved (213→214, 230→229, 492→493)
- geometry: row 174: edges missing in the render at [149, 493]
- geometry: row 252: edges moved (191→193, 206→205, 492→493)
- geometry: row 252: edges missing in the render at [149, 193, 208, 493]
- geometry: column 300: edges moved (252→255, 388→387)
- geometry: column 300: edges missing in the render at [94, 103]
- geometry: column 590: extra edges in the render at [116, 118, 119, 120, 121, 122, 386, 387, 389]
- geometry: column 40: edges moved (388→387)
- content: 536 px differ in 222,253,269,2 (extra or missing)
- content: 29 px differ in 246,96,2,20 (extra or missing)
- content: 27 px differ in 302,93,5,22 (extra or missing)
- content: 21 px differ in 375,96,2,19 (extra or missing)
- content: 16 px differ in 191,249,3,12 (extra or missing)
- content: 14 px differ in 194,261,5,6 (extra or missing)
- content: 10 px differ in 302,106,1,10 (extra or missing)
- content: 6 px differ in 205,248,2,4 (extra or missing)
- content: 4 px differ in 248,92,3,2 (extra or missing)
- content: 4 px differ in 299,92,3,2 (extra or missing)
- content: 4 px differ in 33,118,1,4 (extra or missing)
- content: 4 px differ in 590,118,1,4 (extra or missing)

## Geometry

| Line | Paired (ref→render) | Missing | Extra |
|---|---|---|---|
| row 22 | 14→14 | [] | [] |
| row 78 |  | [] | [] |
| row 121 | 14→14 33→33 590→591 | [34, 591] | [] |
| row 174 | 14→14 33→33 34→34 148→148 213→214 215→215 228→228 230→229 492→493 590→590 591→591 | [149, 493] | [] |
| row 252 | 14→14 33→33 34→34 148→148 191→193 206→205 492→493 590→590 591→591 | [149, 193, 208, 493] | [] |
| column 300 | 1→1 22→22 23→23 78→78 79→79 92→92 93→93 118→118 119→119 120→120 121→121 122→122 123→123 172→172 173→173 177→177 178→178 179→179 250→250 251→251 252→255 257→257 386→386 388→387 389→389 | [94, 103] | [] |
| column 590 | 1→1 22→22 23→23 78→78 79→79 115→115 | [] | [116, 118, 119, 120, 121, 122, 386, 387, 389] |
| column 40 | 1→1 22→22 23→23 78→78 79→79 114→114 115→115 116→116 118→118 119→119 120→120 121→121 122→122 123→123 386→386 388→387 389→389 | [] | [] |

## Colour

| Point | Reference | Render | ΔE |
|---|---|---|---|
| 300,22 | #7f7f7f | #7f7f7f | 0.00 |
| 300,78 | #a3a3a3 | #a3a3a3 | 0.00 |
| 100,121 | #6c6c6c | #6c6c6c | 0.00 |
| 500,121 | #6c6c6c | #6c6c6c | 0.00 |
| 400,190 | #f1f1f1 | #f1f1f1 | 0.00 |
| 40,200 | #f1f1f1 | #f1f1f1 | 0.00 |
| 590,300 | #b4b4b4 | #b5b5b5 | 0.32 |

## Regions that differ

- 222,253,269,2: 536 px
- 246,96,2,20: 29 px
- 302,93,5,22: 27 px
- 375,96,2,19: 21 px
- 191,249,3,12: 16 px
- 194,261,5,6: 14 px
- 302,106,1,10: 10 px
- 205,248,2,4: 6 px
- 248,92,3,2: 4 px
- 299,92,3,2: 4 px
- 33,118,1,4: 4 px
- 590,118,1,4: 4 px

## Deviations (deliberate)

- tab junction and corners (x246, x302, x375; column 300 y94/y103): the tabs record's deviation (refcheck/tabs.md)
- tab pane rim: 1 px strong shadow at its top (row 121, x34/x590) and bottom (y387-389): the tabs record's deviation
- slider knob edges ±1-2 px, track end caps (x149, x493): the slider record's deviations (refcheck/slider@power-1.md)
- PART GAP: the second slider greys its track beyond the computer-sleep value (x221-492, y250-256): no slider state draws a limit; Phase 3/5 (AppKit's NSSlider subclass draws it, or a 'limit' parameter)
- masked: window shadow (WindowServer, Phase 2); traffic lights, pill, title bar corners (part deviations); all text (substitute font; baselines placed from the reference ink and checked on the overlay); toolbar icons, caution icon, padlock (own artwork)
