# refcheck: aboutgui

- Verdict: **FAIL**
- Date: 2026-11-28
- Reference: `aboutgui`
- Render: git `3b3cb69`
- Size: 315×360
- Differing pixels: 0.13 %
- Bars: ΔE ≤ 2.0 fills, ≤ 3.0 gradients (OKLab ×100); geometry 0 px; regions ≥ 4 px over 48

## Failures

- geometry: row 11: extra edges in the render at [25, 26, 33]
- geometry: row 289: edges missing in the render at [109]
- geometry: column 30: edges moved (6→7, 7→8, 20→22, 22→23)
- geometry: column 30: edges missing in the render at [8, 23]
- geometry: column 30: extra edges in the render at [3, 15]
- colour: (110,289) #d3d3d3 vs #cccccc, ΔE 2.16 > 2.0
- content: 33 px differ in 23,7,13,11 (extra or missing)

## Geometry

| Line | Paired (ref→render) | Missing | Extra |
|---|---|---|---|
| row 11 | 14→14 22→22 23→23 24→24 34→34 35→35 36→36 37→37 45→45 46→46 57→57 58→58 67→67 68→68 79→79 80→80 | [] | [25, 26, 33] |
| row 289 | 14→14 107→107 108→108 207→207 208→208 209→209 | [109] | [] |
| column 30 | 1→1 4→4 5→5 6→7 7→8 16→16 17→17 18→18 19→19 20→22 22→23 | [8, 23] | [3, 15] |
| column 157 | 1→1 22→22 23→23 278→278 279→279 298→298 299→299 300→300 301→301 | [] | [] |

## Colour

| Point | Reference | Render | ΔE |
|---|---|---|---|
| 150,1 | #ffffff | #fbfbfb | 1.19 |
| 150,11 | #ededed | #eeeeee | 0.30 |
| 150,22 | #7f7f7f | #7f7f7f | 0.00 |
| 40,100 | #eeeeee | #eeeeee | 0.00 |
| 40,101 | #ffffff | #ffffff | 0.00 |
| 40,103 | #e6e6e6 | #e6e6e6 | 0.00 |
| 150,289 | #393939 | #3d3d3d | 1.54 |
| 110,289 | #d3d3d3 | #cccccc | 2.16 |
| 157,279 | #f7f7f7 | #f3f3f3 | 1.20 |
| 157,299 | #b2b2b2 | #afafaf | 0.96 |

## Regions that differ

- 23,7,13,11: 33 px

## Deviations (deliberate)

- close drop: 14 px tall here (rows 4-17) vs 13 px in filemanager-2, which gadget.close was verified against; the two references disagree by 1 px (part-level, gadget.close)
- push button: the reference has a 2 px outer halo at its sides (x105-106 #fefefe/#f6f6f6) that the button part does not draw; side shading 1 level off (ΔE 2.16 at x110) (part-level, button)
- masked: Apple's X logo and Mac OS X wordmark (Otorongo shows its own mark); title, body and button text (substitute font, judged by placement); window shadow (the WindowServer draws it, Phase 2)
