# refcheck: terminal-appkit

- Verdict: **PASS with accepted deviations**
- Date: 2026-12-17
- Reference: `commandprompt`
- Render: git `d027509+dirty`
- Size: 531×388
- Differing pixels: 0.07 %
- Bars: ΔE ≤ 2.0 fills, ≤ 3.0 gradients (OKLab ×100); geometry 0 px; regions ≥ 4 px over 48

## Accepted differences

Each lies inside a region the recipe accepts, citing the record whose deviations accept it.

- geometry: row 11: extra edge in the render at 25 — accepted: the procedural gel light's recorded deviations (rim and body within a few ΔE; geometry exact) [gadget.close-active]
- geometry: row 11: extra edge in the render at 26 — accepted: the procedural gel light's recorded deviations (rim and body within a few ΔE; geometry exact) [gadget.close-active]
- geometry: row 11: extra edge in the render at 33 — accepted: the procedural gel light's recorded deviations (rim and body within a few ΔE; geometry exact) [gadget.close-active]
- geometry: row 11: extra edge in the render at 47 — accepted: the procedural gel light's recorded deviations (rim and body within a few ΔE; geometry exact) [gadget.minimize-active]
- geometry: row 11: extra edge in the render at 48 — accepted: the procedural gel light's recorded deviations (rim and body within a few ΔE; geometry exact) [gadget.minimize-active]
- geometry: row 11: extra edge in the render at 55 — accepted: the procedural gel light's recorded deviations (rim and body within a few ΔE; geometry exact) [gadget.minimize-active]
- geometry: row 11: extra edge in the render at 56 — accepted: the procedural gel light's recorded deviations (rim and body within a few ΔE; geometry exact) [gadget.minimize-active]
- geometry: row 11: extra edge in the render at 69 — accepted: the procedural gel light's recorded deviations (rim and body within a few ΔE; geometry exact) [gadget.zoom-active]
- geometry: row 11: extra edge in the render at 70 — accepted: the procedural gel light's recorded deviations (rim and body within a few ΔE; geometry exact) [gadget.zoom-active]
- geometry: row 11: extra edge in the render at 77 — accepted: the procedural gel light's recorded deviations (rim and body within a few ΔE; geometry exact) [gadget.zoom-active]
- geometry: row 11: extra edge in the render at 78 — accepted: the procedural gel light's recorded deviations (rim and body within a few ΔE; geometry exact) [gadget.zoom-active]
- content: 24 px differ in 54,5,4,11 (extra or missing) — accepted: the procedural gel light's recorded deviations (rim and body within a few ΔE; geometry exact) [gadget.minimize-active]
- content: 23 px differ in 45,5,4,11 (extra or missing) — accepted: the procedural gel light's recorded deviations (rim and body within a few ΔE; geometry exact) [gadget.minimize-active]
- content: 14 px differ in 23,6,3,10 (extra or missing) — accepted: the procedural gel light's recorded deviations (rim and body within a few ΔE; geometry exact) [gadget.close-active]
- content: 13 px differ in 33,6,3,10 (extra or missing) — accepted: the procedural gel light's recorded deviations (rim and body within a few ΔE; geometry exact) [gadget.close-active]
- content: 5 px differ in 49,17,5,1 (extra or missing) — accepted: the procedural gel light's recorded deviations (rim and body within a few ΔE; geometry exact) [gadget.minimize-active]
- content: 5 px differ in 71,17,5,1 (extra or missing) — accepted: the procedural gel light's recorded deviations (rim and body within a few ΔE; geometry exact) [gadget.zoom-active]

## Geometry

| Line | Paired (ref→render) | Missing | Extra |
|---|---|---|---|
| row 11 | 14→14 22→22 23→23 24→24 34→34 35→35 36→36 37→37 44→44 45→45 46→46 57→57 58→58 59→59 66→66 67→67 68→68 79→79 80→80 81→81 517→517 | [] | [25, 26, 33, 47, 48, 55, 56, 69, 70, 77, 78] |
| row 40 | 14→14 502→502 517→517 | [] | [] |
| row 75 | 14→14 502→502 517→517 | [] | [] |
| row 200 | 14→14 502→502 517→517 | [] | [] |
| row 340 | 14→14 502→502 517→517 | [] | [] |
| column 251 | 1→1 22→22 23→23 365→365 | [] | [] |
| column 100 | 1→1 22→22 23→23 365→365 | [] | [] |
| column 482 | 1→1 22→22 23→23 365→365 | [] | [] |

## Colour

| Point | Reference | Render | ΔE |
|---|---|---|---|
| 7,200 | #dbdbdb | #dadada | 0.31 |
| 13,200 | #a0a0a0 | #9e9e9e | 0.65 |
| 520,200 | #c2c2c2 | #bfbfbf | 0.94 |
| 251,368 | #686868 | #6b6b6b | 1.05 |
| 251,375 | #b6b6b6 | #b5b5b5 | 0.32 |
| 251,385 | #fafafa | #f9f9f9 | 0.30 |

## Regions that differ

- 54,5,4,11: 24 px
- 45,5,4,11: 23 px
- 23,6,3,10: 14 px
- 33,6,3,10: 13 px
- 49,17,5,1: 5 px
- 71,17,5,1: 5 px

## Deviations (deliberate)

- the text: the reference's Monaco is a 1-bit bitmap font, ours the theme's anti-aliased stand-in (docs/decisions/system-font.md): the five text rows and the left of the prompt row are masked, the cursor block (0x55, 6x14) is compared; the split-pane control above the scroller is not built: masked, 14x14; the title: masked as everywhere; the lights: accepted as aboutgui-appkit accepts them; the window is 503x365 with a 24x80 grid at 6x14, text origin (19,26), as measured
