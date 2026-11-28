# refcheck: aboutgui

- Verdict: **PASS with accepted deviations**
- Date: 2026-11-28
- Reference: `aboutgui`
- Render: git `f05de9e+dirty`
- Size: 315×360
- Differing pixels: 0.09 %
- Bars: ΔE ≤ 2.0 fills, ≤ 3.0 gradients (OKLab ×100); geometry 0 px; regions ≥ 4 px over 48

## Accepted differences

Each lies inside a region the recipe accepts, citing the record whose deviations accept it.

- geometry: row 11: extra edge in the render at 25 — accepted: procedural gel shading; outline exact [gadget.close-active]
- geometry: row 11: extra edge in the render at 26 — accepted: procedural gel shading; outline exact [gadget.close-active]
- geometry: row 11: extra edge in the render at 33 — accepted: procedural gel shading; outline exact [gadget.close-active]
- geometry: row 289: edge missing in the render at 109 — accepted: More Info left cap rim antialiasing [button-regular@shutdownwindow-1]
- geometry: column 30: edge moved 6→7 — accepted: procedural gel shading; outline exact [gadget.close-active]
- geometry: column 30: edge moved 7→8 — accepted: procedural gel shading; outline exact [gadget.close-active]
- geometry: column 30: edge missing in the render at 8 — accepted: procedural gel shading; outline exact [gadget.close-active]
- geometry: column 30: extra edge in the render at 3 — accepted: procedural gel shading; outline exact [gadget.close-active]
- colour: (110,289) #d3d3d3 vs #cccccc, ΔE 2.16 > 2.0 — accepted: More Info left cap rim antialiasing [button-regular@shutdownwindow-1]
- content: 14 px differ in 23,6,3,10 (extra or missing) — accepted: procedural gel shading; outline exact [gadget.close-active]
- content: 13 px differ in 33,6,3,10 (extra or missing) — accepted: procedural gel shading; outline exact [gadget.close-active]

## Geometry

| Line | Paired (ref→render) | Missing | Extra |
|---|---|---|---|
| row 11 | 14→14 22→22 23→23 24→24 34→34 35→35 36→36 37→37 45→45 46→46 57→57 58→58 67→67 68→68 79→79 80→80 | [] | [25, 26, 33] |
| row 289 | 14→14 107→107 108→108 207→207 208→208 209→209 | [109] | [] |
| column 30 | 1→1 4→4 5→5 6→7 7→8 16→16 17→17 18→18 19→19 20→20 22→22 23→23 | [8] | [3] |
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

- 23,6,3,10: 14 px
- 33,6,3,10: 13 px

## Deviations (deliberate)

- masked: window shadow (the WindowServer draws it, Phase 2; WINDOWSERVER-AND-SHELL §5)
- masked: text runs (Noto Sans substitutes for Lucida Grande; baselines placed from the reference and checked on the overlay)
- masked: the Mac OS X logo and wordmark (Apple artwork; Otorongo shows its own mark)
- traffic lights (row 11, column 30, regions 23-36,6-16): procedural gel shading; outline exact (gadget.close-active.md, gadget.zoom-disabled.md)
- More Info button left cap (row 289, x109-110, ΔE 2.16): cap rim antialiasing (button-regular@shutdownwindow-1.md)
