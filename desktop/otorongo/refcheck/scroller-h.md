# refcheck: scroller-h

- Verdict: **FAIL**
- Date: 2026-11-28
- Reference: `openfile`
- Render: git `4bb81de+dirty`
- Size: 478×396
- Differing pixels: 0.02 %
- Bars: ΔE ≤ 2.0 fills, ≤ 3.0 gradients (OKLab ×100); geometry 0 px; regions ≥ 4 px over 48

## Failures

- geometry: row 270: edges moved (48→49)
- geometry: row 270: edges missing in the render at [49]
- geometry: row 270: extra edges in the render at [389]
- geometry: row 266: edges moved (47→48, 48→50, 385→388, 388→389)
- geometry: row 266: edges missing in the render at [260, 261, 384, 389, 390]
- geometry: column 300: edges moved (266→269)
- geometry: column 300: edges missing in the render at [269]
- content: 12 px differ in 257,265,4,4 (extra or missing)
- content: 12 px differ in 384,265,6,4 (extra or missing)

## Geometry

| Line | Paired (ref→render) | Missing | Extra |
|---|---|---|---|
| row 270 | 14→14 40→40 42→42 47→47 48→49 255→255 256→256 390→390 394→394 395→395 400→400 405→405 406→406 411→411 416→416 417→417 421→421 422→422 437→437 438→438 464→464 | [49] | [389] |
| row 266 | 14→14 40→40 42→42 47→48 48→50 256→256 257→257 385→388 388→389 405→405 406→406 421→421 422→422 437→437 438→438 464→464 | [260, 261, 384, 389, 390] | [] |
| column 45 | 1→1 22→22 23→23 77→77 78→78 97→97 116→116 263→263 265→265 333→333 334→334 335→335 352→352 354→354 355→355 373→373 | [] | [] |
| column 150 | 1→1 22→22 23→23 45→45 59→59 62→62 63→63 77→77 78→78 97→97 116→116 217→217 218→218 220→220 224→224 225→225 263→263 299→299 300→300 319→319 323→323 333→333 334→334 341→341 342→342 344→344 345→345 346→346 347→347 348→348 353→353 354→354 355→355 356→356 373→373 | [] | [] |
| column 300 | 1→1 22→22 23→23 43→43 44→44 63→63 64→64 65→65 77→77 78→78 87→87 88→88 89→89 90→90 263→263 264→264 265→265 266→269 276→276 277→277 278→278 299→299 300→300 319→319 323→323 333→333 334→334 339→339 340→340 346→346 348→348 353→353 354→354 355→355 356→356 373→373 | [269] | [] |
| column 400 | 1→1 22→22 23→23 77→77 78→78 263→263 265→265 299→299 300→300 319→319 323→323 333→333 334→334 341→341 342→342 347→347 348→348 353→353 354→354 355→355 373→373 | [] | [] |

## Colour

| Point | Reference | Render | ΔE |
|---|---|---|---|
| 150,270 | #f1f1f1 | #f1f1f1 | 0.00 |
| 150,264 | #c0c0c0 | #c0c0c0 | 0.00 |
| 150,276 | #f4f4f4 | #f4f4f4 | 0.00 |
| 300,270 | #529aec | #5a9de8 | 1.36 |
| 300,266 | #8cb8e6 | #8db5e0 | 1.00 |
| 398,265 | #f2f2f2 | #f3f3f3 | 0.30 |

## Regions that differ

- 257,265,4,4: 12 px
- 384,265,6,4: 12 px

## Deviations (deliberate)

- thumb end caps approximated as in scroller-v (12 px per cap differ)
- far-end socket edge sits 1 px right of Jaguar's (x48 vs x49 on row 270)
- thumb wave: as in scroller-v, the body's wave is modelled as 8 px
  light / 8 px dark bands at 3.5 % (`scrollthumb.h`, the same `stripes`
  rotated); Jaguar's is a smooth 16 px wave, so some body edges sit 1-3 px
  off on scan lines through the thumb
