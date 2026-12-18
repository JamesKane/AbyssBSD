# refcheck: texteditor-live

- Verdict: **PASS with accepted deviations**
- Date: 2026-11-28
- Reference: `texteditor`
- Render: git `30d3df8`
- Size: 503×496
- Differing pixels: 0.41 %
- Bars: ΔE ≤ 2.0 fills, ≤ 3.0 gradients (OKLab ×100); geometry 0 px; regions ≥ 4 px over 48

## Accepted differences

Each lies inside a region the recipe accepts, citing the record whose deviations accept it.

- geometry: row 11: edge moved 27→26 — accepted: TextEdit's modified document: a dot in the close light [live-window-state]
- geometry: row 11: edge moved 32→33 — accepted: TextEdit's modified document: a dot in the close light [live-window-state]
- geometry: row 11: extra edge in the render at 25 — accepted: TextEdit's modified document: a dot in the close light [live-window-state]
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
- content: 21 px differ in 27,9,5,5 (extra or missing) — accepted: TextEdit's modified document: a dot in the close light [live-window-state]
- content: 14 px differ in 23,6,3,10 (extra or missing) — accepted: TextEdit's modified document: a dot in the close light [live-window-state]
- content: 13 px differ in 33,6,3,10 (extra or missing) — accepted: TextEdit's modified document: a dot in the close light [live-window-state]
- content: 5 px differ in 49,17,5,1 (extra or missing) — accepted: the procedural gel light's recorded deviations (rim and body within a few ΔE; geometry exact) [gadget.minimize-active]
- content: 5 px differ in 71,17,5,1 (extra or missing) — accepted: the procedural gel light's recorded deviations (rim and body within a few ΔE; geometry exact) [gadget.zoom-active]

## Geometry

| Line | Paired (ref→render) | Missing | Extra |
|---|---|---|---|
| row 11 | 14→14 22→22 23→23 24→24 27→26 32→33 34→34 35→35 36→36 37→37 44→44 45→45 46→46 57→57 58→58 59→59 66→66 67→67 68→68 79→79 80→80 81→81 489→489 | [] | [25, 47, 48, 55, 56, 69, 70, 77, 78] |
| row 248 | 489→489 | [] | [] |
| row 466 | 482→482 483→483 484→484 486→486 487→487 488→488 489→489 | [] | [] |
| column 251 | 1→1 22→22 473→473 | [] | [] |
| column 100 | 1→1 22→22 473→473 | [] | [] |
| column 482 | 1→1 22→22 466→466 467→467 468→468 470→470 471→471 472→472 473→473 | [] | [] |

## Colour

| Point | Reference | Render | ΔE |
|---|---|---|---|
| 7,248 | #dbdbdb | #dadada | 0.31 |
| 13,248 | #9f9f9f | #9e9e9e | 0.33 |
| 495,248 | #dbdbdb | #dadada | 0.31 |
| 251,473 | #515151 | #545454 | 1.10 |
| 251,480 | #939393 | #949494 | 0.33 |
| 251,490 | #eeeeee | #eeeeee | 0.00 |
| 3,480 | #f9f9f9 | #f8f8f8 | 0.30 |
| 499,485 | #fcfcfc | #fcfcfc | 0.00 |
| 60,3 | #f1f1f1 | #f1f1f1 | 0.00 |
| 150,12 | #e6e6e6 | #e6e6e6 | 0.00 |

## Regions that differ

- 54,5,4,11: 24 px
- 45,5,4,11: 23 px
- 27,9,5,5: 21 px
- 23,6,3,10: 14 px
- 33,6,3,10: 13 px
- 49,17,5,1: 5 px
- 71,17,5,1: 5 px

## Deviations (deliberate)

- the close light carries no modified-document dot, and a server-drawn frame always has three working lights and a grow box (live-window-state.md)
- the lights are the verified procedural gel drops (gadget.minimize-active.md, gadget.zoom-active.md)
- title text in Noto Sans (masked; window.title.md)
