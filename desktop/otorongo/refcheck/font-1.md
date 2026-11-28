# refcheck: font-1

- Verdict: **FAIL**
- Date: 2026-11-28
- Reference: `font-1`
- Render: git `3b3cb69`
- Size: 312×232
- Differing pixels: 0.27 %
- Bars: ΔE ≤ 2.0 fills, ≤ 3.0 gradients (OKLab ×100); geometry 0 px; regions ≥ 4 px over 48

## Failures

- geometry: row 120: extra edges in the render at [304, 305]
- geometry: row 160: extra edges in the render at [304, 305]
- geometry: row 203: edges moved (207→208, 208→209, 216→217, 217→218, 218→219)
- geometry: row 203: edges missing in the render at [209, 210, 219]
- geometry: column 123: edges moved (56→57)
- geometry: column 123: edges missing in the render at [57, 151, 152, 153]
- geometry: column 296: edges missing in the render at [151, 152, 153]
- content: 14 px differ in 291,80,4,6 (extra or missing)
- content: 12 px differ in 118,86,4,4 (extra or missing)
- content: 10 px differ in 118,100,4,4 (extra or missing)
- content: 7 px differ in 291,103,3,4 (extra or missing)
- content: 7 px differ in 120,152,7,1 (extra or missing)
- content: 7 px differ in 293,152,7,1 (extra or missing)

## Geometry

| Line | Paired (ref→render) | Missing | Extra |
|---|---|---|---|
| row 120 | 6→6 8→8 9→9 116→116 131→131 133→133 240→240 255→255 256→256 259→259 260→260 289→289 | [] | [304, 305] |
| row 160 | 6→6 8→8 9→9 116→116 118→118 121→121 122→122 125→125 126→126 131→131 133→133 240→240 255→255 256→256 259→259 260→260 289→289 291→291 294→294 295→295 298→298 299→299 | [] | [304, 305] |
| row 203 | 6→6 94→94 96→96 104→104 105→105 200→200 201→201 207→208 208→209 216→217 217→218 218→219 | [209, 210, 219] | [] |
| column 60 | 16→16 17→17 48→48 49→49 128→128 145→145 | [] | [] |
| column 123 | 1→1 16→16 17→17 48→48 49→49 50→50 55→55 56→57 84→84 85→85 105→105 106→106 157→157 158→158 163→163 168→168 169→169 174→174 179→179 180→180 184→184 185→185 194→194 195→195 211→211 212→212 213→213 | [57, 151, 152, 153] | [] |
| column 190 | 1→1 16→16 17→17 48→48 49→49 66→66 185→185 194→194 195→195 211→211 212→212 213→213 | [] | [] |
| column 296 | 1→1 16→16 17→17 48→48 49→49 50→50 70→70 73→73 74→74 75→75 80→80 81→81 108→108 109→109 157→157 158→158 163→163 168→168 169→169 174→174 179→179 180→180 184→184 185→185 | [151, 152, 153] | [] |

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

- 291,80,4,6: 14 px
- 118,86,4,4: 12 px
- 118,100,4,4: 10 px
- 291,103,3,4: 7 px
- 120,152,7,1: 7 px
- 293,152,7,1: 7 px

## Deviations (deliberate)

- sizes list: Jaguar draws no right frame line (its scroller meets the window body at x304); listview.frame always draws four sides, so x304 gains a #c3c3c3 line (one column; part/AppKit-level)
- scroller thumbs (family y84-105, sizes y80-108): end caps differ (known scrollthumb deviation, refcheck/scroller-v.md)
- scroll track: the shading ramp above the arrows (rows 141-152, to #898989) is missing, and the top end ramp starts 1 px late (part-level, scrolltrack; cf. scroller-v 'far socket 1 px off')
- Extras pull-down: the arrow tip and the cap's right-end shading are antialiased differently (a few levels; row 203 edges within 1 px; popup.small passed alone over a clean column)
- masked: utility traffic lights (no 11 px utility light part yet), resize grip (no part yet), title, headers and list text (substitute font), panel frame line and shadow outside the body (WindowServer, Phase 2)
