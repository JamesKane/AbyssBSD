# refcheck: openfile

- Verdict: **FAIL**
- Date: 2026-11-28
- Reference: `openfile`
- Render: git `3b3cb69`
- Size: 478×396
- Differing pixels: 0.12 %
- Bars: ΔE ≤ 2.0 fills, ≤ 3.0 gradients (OKLab ×100); geometry 0 px; regions ≥ 4 px over 48

## Failures

- geometry: row 52: extra edges in the render at [376]
- geometry: row 106: edges missing in the render at [218]
- geometry: row 270: edges moved (48→49)
- geometry: row 270: edges missing in the render at [49]
- geometry: row 270: extra edges in the render at [389]
- geometry: row 308: edges moved (99→100, 431→430)
- geometry: row 308: extra edges in the render at [101, 426, 429]
- geometry: row 344: edges missing in the render at [40, 274]
- geometry: row 344: extra edges in the render at [366, 367, 440]
- geometry: column 150: edges moved (62→63)
- geometry: column 150: edges missing in the render at [59, 63, 323, 356]
- geometry: column 150: extra edges in the render at [46, 297, 298, 318]
- geometry: column 230: edges missing in the render at [323]
- geometry: column 230: extra edges in the render at [297, 298, 318]
- geometry: column 370: edges moved (266→269, 335→336)
- geometry: column 370: edges missing in the render at [269, 323]
- geometry: column 370: extra edges in the render at [297, 298, 318, 337, 351]
- colour: (215,106) #95a8c3 vs #bfc9d7, ΔE 10.87 > 2.0
- content: 18 px differ in 212,103,5,6 (extra or missing)
- content: 12 px differ in 257,265,4,4 (extra or missing)
- content: 12 px differ in 384,265,6,4 (extra or missing)

## Geometry

| Line | Paired (ref→render) | Missing | Extra |
|---|---|---|---|
| row 52 | 14→14 149→149 150→150 151→151 357→357 358→358 377→377 378→378 379→379 | [] | [376] |
| row 106 | 14→14 40→40 211→211 212→212 422→422 437→437 438→438 | [218] | [] |
| row 270 | 14→14 40→40 42→42 47→47 48→49 255→255 256→256 390→390 394→394 395→395 400→400 405→405 406→406 411→411 416→416 417→417 421→421 422→422 437→437 438→438 | [49] | [389] |
| row 308 | 14→14 99→100 103→103 427→427 431→430 | [] | [101, 426, 429] |
| row 344 | 14→14 38→38 39→39 180→180 181→181 182→182 272→272 273→273 352→352 353→353 354→354 | [40, 274] | [366, 367, 440] |
| column 30 | 1→1 22→22 23→23 | [] | [] |
| column 150 | 1→1 22→22 23→23 45→45 62→63 77→77 263→263 299→299 300→300 319→319 333→333 334→334 353→353 354→354 355→355 | [59, 63, 323, 356] | [46, 297, 298, 318] |
| column 230 | 1→1 22→22 23→23 43→43 44→44 63→63 64→64 65→65 77→77 78→78 263→263 299→299 300→300 319→319 | [323] | [297, 298, 318] |
| column 370 | 1→1 22→22 23→23 43→43 44→44 63→63 64→64 65→65 77→77 263→263 264→264 265→265 266→269 276→276 277→277 278→278 299→299 300→300 319→319 335→336 350→350 352→352 | [269, 323] | [297, 298, 318, 337, 351] |

## Colour

| Point | Reference | Render | ΔE |
|---|---|---|---|
| 200,1 | #ffffff | #fbfbfb | 1.19 |
| 200,11 | #eeeeee | #eeeeee | 0.00 |
| 200,22 | #7f7f7f | #7f7f7f | 0.00 |
| 30,24 | #ffffff | #ffffff | 0.00 |
| 30,26 | #eaeaea | #eaeaea | 0.00 |
| 30,300 | #ffffff | #ffffff | 0.00 |
| 150,106 | #bfd8fa | #bfd8fa | 0.00 |
| 215,106 | #95a8c3 | #bfc9d7 | 10.87 |
| 230,150 | #f3f3f3 | #f3f3f3 | 0.00 |
| 430,150 | #fafafa | #fafafa | 0.00 |
| 300,270 (gradient) | #529aec | #5a9de8 | 1.36 |
| 150,270 (gradient) | #f1f1f1 | #f1f1f1 | 0.00 |
| 150,77 | #7c7c7c | #7c7c7c | 0.00 |
| 150,278 | #dddddd | #dddddd | 0.00 |
| 300,310 | #ffffff | #ffffff | 0.00 |
| 100,308 | #b2cee8 | #bad4ea | 1.95 |
| 110,344 | #ebebeb | #e7e7e7 | 1.21 |
| 400,344 | #f4f4f4 | #f4f4f4 | 0.00 |

## Regions that differ

- 212,103,5,6: 18 px
- 257,265,4,4: 12 px
- 384,265,6,4: 12 px

## Deviations (deliberate)

- focus ring: in openfile the ring stays outside the field (the field's inner rows 299 #c3c3c3 and 318 #fefefe are untinted); focusring, verified on tasks-1's search field, also tints the field's first inner row (part-level, focusring; the two references differ)
- disabled Open button: its rounded ends are lighter than the reference (x370: #dddddd vs #b9b9b9 on row 335, #e5e5e5 vs #bdbdbd on row 351); it passed alone with alpha recovery (part-level, button disabled)
- browser arrow on a focused selection: the reference draws it blue-grey (#8fa2bc); browser.arrow has only the dark path variant and the light grey one (part-level, browser.arrow needs an on-focused-selection variant)
- horizontal scroller: thumb end caps and the far socket 1 px (known, refcheck/scroller-h.md); pop-up and push buttons: rounded-end antialiasing within 1 px
- masked: title, labels, button labels, browser names and Apple's folder icons (substitute font; Otorongo's own icons), the caret, resize grip (no part yet), window shadow (WindowServer, Phase 2)
- a dialog body uses the lighter tab-pane pinstripe (ff f1 ea f1), drawn here with pinstripe.tab from y23: AppKit needs a panel/dialog body variant
