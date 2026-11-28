# refcheck: power-1

- Verdict: **FAIL**
- Date: 2026-11-28
- Reference: `power-1`
- Render: git `ff52b4e+dirty`
- Size: 623×460
- Differing pixels: 0.06 %
- Bars: ΔE ≤ 2.0 fills, ≤ 3.0 gradients (OKLab ×100); geometry 0 px; regions ≥ 4 px over 48

## Failures

- geometry: row 174: edges moved (213→214, 230→229, 492→493)
- geometry: row 174: edges missing in the render at [149, 493]
- geometry: row 252: edges moved (191→193, 206→205, 492→493, 493→490)
- geometry: row 252: edges missing in the render at [149, 193, 208]
- geometry: column 590: extra edges in the render at [389]
- content: 16 px differ in 191,249,3,12 (extra or missing)
- content: 14 px differ in 194,261,5,6 (extra or missing)
- content: 6 px differ in 205,248,2,4 (extra or missing)

## Geometry

| Line | Paired (ref→render) | Missing | Extra |
|---|---|---|---|
| row 22 | 14→14 | [] | [] |
| row 78 |  | [] | [] |
| row 121 | 14→14 33→33 34→34 590→590 591→591 | [] | [] |
| row 174 | 14→14 33→33 34→34 148→148 213→214 215→215 228→228 230→229 492→493 590→590 591→591 | [149, 493] | [] |
| row 252 | 14→14 33→33 34→34 148→148 191→193 206→205 492→493 493→490 590→590 591→591 | [149, 193, 208] | [] |
| column 300 | 1→1 22→22 23→23 78→78 79→79 92→92 93→93 94→94 103→103 118→118 119→119 120→120 121→121 122→122 123→123 172→172 173→173 177→177 178→178 179→179 250→250 251→251 252→252 257→257 386→386 388→388 389→389 | [] | [] |
| column 590 | 1→1 22→22 23→23 78→78 79→79 115→115 | [] | [389] |
| column 40 | 1→1 22→22 23→23 78→78 79→79 114→114 115→115 116→116 118→118 119→119 120→120 121→121 122→122 123→123 386→386 388→388 389→389 | [] | [] |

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

- 191,249,3,12: 16 px
- 194,261,5,6: 14 px
- 205,248,2,4: 6 px

## Deviations (deliberate)

- masked: window shadow (the WindowServer draws it, Phase 2; WINDOWSERVER-AND-SHELL §5)
- masked: text runs (Noto Sans substitutes for Lucida Grande; baselines placed from the reference and checked on the overlay)
- masked: icons and the padlock (own artwork; refcheck/parts-icons.md)
- masked: traffic lights, pill and title-bar corner pixels (recorded part deviations: gadget.close-active.md, gadget.pill.md, window.titlebar-active.md)
- slider knobs (rows 174, 252; regions 191-206,248-267): knob shadow ΔE 3.3, knob tip 1 px soft (slider@power-1.md; slider-limit@power-1.md)
- slider track end caps x149, x492-493: plain rounded ends without Jaguar's inner highlight (slider@power-1.md)
- tab pane: bottom shadow rows and corner ramps within 1-7 levels, band edge column (tabs.md) (column 590, y389)
