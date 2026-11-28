# refcheck: keyboard-1

- Verdict: **FAIL**
- Date: 2026-11-28
- Reference: `keyboard-1`
- Render: git `ff52b4e+dirty`
- Size: 623×568
- Differing pixels: 0.05 %
- Bars: ΔE ≤ 2.0 fills, ≤ 3.0 gradients (OKLab ×100); geometry 0 px; regions ≥ 4 px over 48

## Failures

- geometry: row 183: edges moved (33→34, 118→120, 227→228, 228→230, 243→244, 265→266, 266→263, 358→360, 445→446, 446→448, 461→462, 505→506, 506→503)
- geometry: row 183: edges missing in the render at [34, 229, 244, 447, 462, 592]
- geometry: column 300: extra edges in the render at [269, 526]
- geometry: column 40: extra edges in the render at [526]
- geometry: column 140: extra edges in the render at [526]
- geometry: column 311: extra edges in the render at [269, 526]
- content: 29 px differ in 235,191,7,11 (extra or missing)
- content: 18 px differ in 241,180,3,12 (extra or missing)
- content: 14 px differ in 228,178,4,6 (extra or missing)
- content: 10 px differ in 168,197,2,5 (extra or missing)
- content: 10 px differ in 408,197,2,5 (extra or missing)
- content: 10 px differ in 475,197,2,5 (extra or missing)
- content: 8 px differ in 454,193,4,4 (extra or missing)
- content: 5 px differ in 246,110,5,1 (extra or missing)
- content: 4 px differ in 446,179,2,3 (extra or missing)
- content: 4 px differ in 459,189,3,2 (extra or missing)

## Geometry

| Line | Paired (ref→render) | Missing | Extra |
|---|---|---|---|
| row 22 | 14→14 | [] | [] |
| row 78 |  | [] | [] |
| row 120 | 14→14 33→33 34→34 591→591 592→592 | [] | [] |
| row 183 | 14→14 33→34 117→117 118→120 227→228 228→230 242→242 243→244 265→266 266→263 311→311 312→312 357→357 358→360 445→446 446→448 460→460 461→462 505→506 506→503 591→591 | [34, 229, 244, 447, 462, 592] | [] |
| row 300 | 14→14 33→33 34→34 591→591 592→592 | [] | [] |
| column 300 | 1→1 22→22 23→23 78→78 79→79 91→91 92→92 114→114 115→115 117→117 118→118 119→119 120→120 121→121 122→122 243→243 245→245 246→246 247→247 248→248 266→266 270→270 525→525 528→528 529→529 | [] | [269, 526] |
| column 590 | 1→1 22→22 23→23 78→78 79→79 114→114 115→115 116→116 117→117 118→118 119→119 120→120 121→121 122→122 525→525 529→529 | [] | [] |
| column 40 | 1→1 22→22 23→23 78→78 79→79 114→114 115→115 117→117 118→118 119→119 120→120 121→121 122→122 525→525 528→528 529→529 | [] | [526] |
| column 140 | 1→1 22→22 23→23 78→78 79→79 114→114 115→115 117→117 118→118 119→119 120→120 121→121 122→122 181→181 182→182 183→183 188→188 525→525 528→528 529→529 | [] | [526] |
| column 311 | 1→1 22→22 23→23 78→78 79→79 91→91 92→92 114→114 115→115 117→117 118→118 119→119 120→120 121→121 122→122 146→146 228→228 243→243 245→245 246→246 247→247 248→248 266→266 270→270 525→525 528→528 529→529 | [] | [269, 526] |

## Colour

| Point | Reference | Render | ΔE |
|---|---|---|---|
| 300,22 | #7f7f7f | #7f7f7f | 0.00 |
| 300,78 | #a3a3a3 | #a3a3a3 | 0.00 |
| 120,120 | #6c6c6c | #6c6c6c | 0.00 |
| 500,120 | #6c6c6c | #6c6c6c | 0.00 |
| 311,180 | #878787 | #888888 | 0.33 |
| 590,300 | #eaeaea | #eaeaea | 0.00 |
| 140,183 | #939393 | #939393 | 0.00 |
| 300,400 | #eaeaea | #eaeaea | 0.00 |

## Regions that differ

- 235,191,7,11: 29 px
- 241,180,3,12: 18 px
- 228,178,4,6: 14 px
- 168,197,2,5: 10 px
- 408,197,2,5: 10 px
- 475,197,2,5: 10 px
- 454,193,4,4: 8 px
- 246,110,5,1: 5 px
- 446,179,2,3: 4 px
- 459,189,3,2: 4 px

## Deviations (deliberate)

- masked: window shadow (the WindowServer draws it, Phase 2; WINDOWSERVER-AND-SHELL §5)
- masked: text runs (Noto Sans substitutes for Lucida Grande; baselines placed from the reference and checked on the overlay)
- masked: icons and the padlock (own artwork; refcheck/parts-icons.md)
- masked: traffic lights, pill and title-bar corner pixels (recorded part deviations: gadget.close-active.md, gadget.pill.md, window.titlebar-active.md)
- graduated sliders (row 183; regions 228-244,178-202 and 446-459,179-193): knob shadow and tip, end-cap ramp (slider-graduated@keyboard-1.md, slider@power-1.md)
- slider ticks (regions x168, 408, 475 at y197): antialiased at a fractional period instead of floored to whole pixels (slider-graduated@keyboard-1.md; the engine now has floor(), the part does not use it yet)
- tab pane: bottom shadow rows and corner ramps within 1-7 levels, band edge column (tabs.md) (row 526 at columns 40, 140, 300, 311; region 246,110: tab top corner)
- focus ring bottom halo y269: within 3 levels, flagged by the edge detector (textfield-focused@tasks-1.md passes)
