# refcheck: font-1

- Verdict: **PASS with accepted deviations**
- Date: 2026-11-28
- Reference: `font-1`
- Render: git `b940e11+dirty`
- Size: 312×232
- Differing pixels: 0.16 %
- Bars: ΔE ≤ 2.0 fills, ≤ 3.0 gradients (OKLab ×100); geometry 0 px; regions ≥ 4 px over 48

## Accepted differences

Each lies inside a region the recipe accepts, citing the record whose deviations accept it.

- geometry: row 203: edge moved 207→208 — accepted: pull-down arrow: hinted bitmap vs vector [popup-small-pulldown@font-1]
- geometry: row 203: edge moved 208→209 — accepted: pull-down arrow: hinted bitmap vs vector [popup-small-pulldown@font-1]
- geometry: row 203: edge moved 216→217 — accepted: pull-down arrow: hinted bitmap vs vector [popup-small-pulldown@font-1]
- geometry: row 203: edge moved 217→218 — accepted: pull-down arrow: hinted bitmap vs vector [popup-small-pulldown@font-1]
- geometry: row 203: edge moved 218→219 — accepted: pull-down arrow: hinted bitmap vs vector [popup-small-pulldown@font-1]
- geometry: row 203: edge missing in the render at 209 — accepted: pull-down arrow: hinted bitmap vs vector [popup-small-pulldown@font-1]
- geometry: row 203: edge missing in the render at 210 — accepted: pull-down arrow: hinted bitmap vs vector [popup-small-pulldown@font-1]
- geometry: row 203: edge missing in the render at 219 — accepted: pull-down arrow: hinted bitmap vs vector [popup-small-pulldown@font-1]
- content: 13 px differ in 291,81,4,5 (extra or missing) — accepted: thumb cap (top) [scroller-v]
- content: 12 px differ in 118,86,4,4 (extra or missing) — accepted: thumb cap (top) [scroller-v]
- content: 10 px differ in 118,100,4,4 (extra or missing) — accepted: thumb cap (bottom) [scroller-v]
- content: 7 px differ in 291,103,3,4 (extra or missing) — accepted: thumb cap (bottom) [scroller-v]

## Geometry

| Line | Paired (ref→render) | Missing | Extra |
|---|---|---|---|
| row 120 | 6→6 8→8 9→9 116→116 131→131 133→133 240→240 255→255 256→256 259→259 260→260 289→289 | [] | [] |
| row 160 | 6→6 8→8 9→9 116→116 118→118 121→121 122→122 125→125 126→126 131→131 133→133 240→240 255→255 256→256 259→259 260→260 289→289 291→291 294→294 295→295 298→298 299→299 | [] | [] |
| row 203 | 6→6 94→94 96→96 104→104 105→105 200→200 201→201 207→208 208→209 216→217 217→218 218→219 | [209, 210, 219] | [] |
| column 60 | 1→1 16→16 17→17 48→48 49→49 128→128 145→145 | [] | [] |
| column 123 | 1→1 16→16 17→17 48→48 49→49 50→50 55→55 56→56 57→57 84→84 85→85 105→105 106→106 151→151 152→152 153→153 157→157 158→158 163→163 168→168 169→169 174→174 179→179 180→180 184→184 185→185 194→194 195→195 211→211 212→212 213→213 | [] | [] |
| column 190 | 1→1 16→16 17→17 48→48 49→49 66→66 185→185 194→194 195→195 211→211 212→212 213→213 | [] | [] |
| column 296 | 1→1 16→16 17→17 48→48 49→49 50→50 70→70 73→73 74→74 75→75 80→80 81→81 108→108 109→109 151→151 152→152 153→153 157→157 158→158 163→163 168→168 169→169 174→174 179→179 180→180 184→184 185→185 218→218 219→219 220→220 221→221 | [] | [] |

## Colour

| Point | Reference | Render | ΔE |
|---|---|---|---|
| 100,8 | #e6e6e6 | #e6e6e6 | 0.00 |
| 100,16 | #737373 | #737373 | 0.00 |
| 150,20 | #eeeeee | #eeeeee | 0.00 |
| 60,48 | #7c7c7c | #7c7c7c | 0.00 |
| 60,185 | #dddddd | #dddddd | 0.00 |
| 8,120 | #c3c3c3 | #c3c3c3 | 0.00 |
| 131,120 | #c3c3c3 | #c3c3c3 | 0.00 |
| 255,120 | #c3c3c3 | #c3c3c3 | 0.00 |
| 200,57 | #d4d4d4 | #d4d4d4 | 0.00 |
| 100,136 | #d4d4d4 | #d4d4d4 | 0.00 |
| 123,95 (gradient) | #4f98eb | #5a9de8 | 1.91 |
| 296,95 (gradient) | #5ba2ef | #5a9de8 | 1.55 |
| 123,160 | #434343 | #434343 | 0.00 |
| 247,120 (gradient) | #f7f7f7 | #f7f7f7 | 0.00 |
| 150,203 | #e5e5e5 | #e5e5e5 | 0.00 |

## Regions that differ

- 291,81,4,5: 13 px
- 118,86,4,4: 12 px
- 118,100,4,4: 10 px
- 291,103,3,4: 7 px

## Deviations (deliberate)

- masked: window shadow (the WindowServer draws it, Phase 2; WINDOWSERVER-AND-SHELL §5)
- masked: text runs (Noto Sans substitutes for Lucida Grande; baselines placed from the reference and checked on the overlay)
- pull-down arrow (row 203): hinted bitmap vs vector triangle, 1 px (popup-small-pulldown@font-1.md)
- vertical scroller thumb caps (regions 291,81; 291,103; 118,86; 118,100): glassy cap highlight approximated (scroller-v.md)
- utility lights: the ring's faint 1 px outer antialiasing not drawn (part-utility-lights.md)
