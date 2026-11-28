# refcheck: aboutgui-appkit

- Verdict: **PASS with accepted deviations**
- Date: 2026-11-28
- Reference: `aboutgui`
- Render: git `4c3a77b+dirty`
- Size: 315×360
- Differing pixels: 0.06 %
- Bars: ΔE ≤ 2.0 fills, ≤ 3.0 gradients (OKLab ×100); geometry 0 px; regions ≥ 4 px over 48

## Accepted differences

Each lies inside a region the recipe accepts, citing the record whose deviations accept it.

- geometry: row 11: extra edge in the render at 25 — accepted: the procedural gel light's recorded deviations (rim and body within a few ΔE; geometry exact) [gadget.close-active]
- geometry: row 11: extra edge in the render at 26 — accepted: the procedural gel light's recorded deviations (rim and body within a few ΔE; geometry exact) [gadget.close-active]
- geometry: row 11: extra edge in the render at 33 — accepted: the procedural gel light's recorded deviations (rim and body within a few ΔE; geometry exact) [gadget.close-active]
- geometry: row 289: edge missing in the render at 109 — accepted: More Info left cap rim antialiasing (as Phase 1 accepted it) [button-regular@shutdownwindow-1]
- colour: (110,289) #d3d3d3 vs #cccccc, ΔE 2.16 > 2.0 — accepted: More Info left cap rim antialiasing (as Phase 1 accepted it) [button-regular@shutdownwindow-1]
- content: 14 px differ in 23,6,3,10 (extra or missing) — accepted: the procedural gel light's recorded deviations (rim and body within a few ΔE; geometry exact) [gadget.close-active]
- content: 13 px differ in 33,6,3,10 (extra or missing) — accepted: the procedural gel light's recorded deviations (rim and body within a few ΔE; geometry exact) [gadget.close-active]

## Geometry

| Line | Paired (ref→render) | Missing | Extra |
|---|---|---|---|
| row 11 | 14→14 22→22 23→23 24→24 34→34 35→35 36→36 37→37 45→45 46→46 57→57 58→58 67→67 68→68 79→79 80→80 301→301 | [] | [25, 26, 33] |
| row 180 | 14→14 301→301 | [] | [] |
| row 330 | 14→14 301→301 | [] | [] |
| row 289 | 14→14 107→107 108→108 207→207 208→208 209→209 301→301 | [109] | [] |
| column 157 | 1→1 22→22 23→23 278→278 279→279 298→298 299→299 300→300 301→301 337→337 | [] | [] |
| column 100 | 1→1 22→22 23→23 337→337 | [] | [] |
| column 296 | 1→1 22→22 23→23 337→337 | [] | [] |

## Colour

| Point | Reference | Render | ΔE |
|---|---|---|---|
| 7,180 | #dbdbdb | #dadada | 0.31 |
| 13,180 | #a0a0a0 | #9e9e9e | 0.65 |
| 307,180 | #dbdbdb | #dadada | 0.31 |
| 157,337 | #515151 | #545454 | 1.10 |
| 157,345 | #a0a0a0 | #9f9f9f | 0.32 |
| 157,355 | #f3f3f3 | #f3f3f3 | 0.00 |
| 3,345 | #f9f9f9 | #f9f9f9 | 0.00 |
| 310,350 | #fbfbfb | #fbfbfb | 0.00 |
| 60,3 | #f1f1f1 | #f1f1f1 | 0.00 |
| 150,12 | #e6e6e6 | #e6e6e6 | 0.00 |
| 150,289 | #393939 | #3d3d3d | 1.54 |
| 110,289 | #d3d3d3 | #cccccc | 2.16 |
| 157,279 | #f7f7f7 | #f3f3f3 | 1.20 |
| 157,299 | #b2b2b2 | #afafaf | 0.96 |
| 40,100 | #eeeeee | #eeeeee | 0.00 |
| 40,101 | #ffffff | #ffffff | 0.00 |
| 40,103 | #e6e6e6 | #e6e6e6 | 0.00 |

## Regions that differ

- 23,6,3,10: 14 px
- 33,6,3,10: 13 px

## Deviations (deliberate)

None recorded.
