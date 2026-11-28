# refcheck: openfile

- Verdict: **FAIL**
- Date: 2026-11-28
- Reference: `openfile`
- Render: git `f05de9e+dirty`
- Size: 478×396
- Differing pixels: 0.10 %
- Bars: ΔE ≤ 2.0 fills, ≤ 3.0 gradients (OKLab ×100); geometry 0 px; regions ≥ 4 px over 48

## Failures

- geometry: column 150: edge missing in the render at 356

## Accepted differences

Each lies inside a region the recipe accepts, citing the record whose deviations accept it.

- geometry: row 52: edge missing in the render at 151 — accepted: cap rim thickness (left cap) [popup@appearance-1]
- geometry: row 52: extra edge in the render at 376 — accepted: cap rim thickness (arrow cap right end) [popup@appearance-1]
- geometry: row 106: edge moved 218→216 — accepted: browser.arrow: Jaguar 9 rows, ours 7 (focused tint) [parts-containers]
- geometry: row 270: edge moved 48→49 — accepted: far-end socket 1 px [scroller-h]
- geometry: row 270: edge missing in the render at 49 — accepted: far-end socket 1 px [scroller-h]
- geometry: row 270: extra edge in the render at 389 — accepted: thumb cap (right) [scroller-h]
- geometry: row 344: edge missing in the render at 40 — accepted: cap rim antialiasing (Add to Favorites, left cap) [button-regular@shutdownwindow-1]
- geometry: row 344: edge missing in the render at 274 — accepted: cap rim antialiasing (Cancel, left cap) [button-regular@shutdownwindow-1]
- geometry: row 344: extra edge in the render at 367 — accepted: disabled cap rim (Open, left cap) [button-disabled@openfile]
- geometry: column 150: edge moved 62→63 — accepted: cap rim thickness (left cap) [popup@appearance-1]
- geometry: column 150: edge missing in the render at 59 — accepted: cap rim thickness (left cap) [popup@appearance-1]
- geometry: column 150: edge missing in the render at 63 — accepted: cap rim thickness (left cap) [popup@appearance-1]
- geometry: column 150: extra edge in the render at 46 — accepted: cap rim thickness (left cap) [popup@appearance-1]
- geometry: column 370: edge moved 266→269 — accepted: thumb wave: body edges 1-3 px off (horizontal thumb, as in scroller-h) [scroller-v]
- geometry: column 370: edge moved 335→336 — accepted: disabled cap rim (Open, left cap) [button-disabled@openfile]
- geometry: column 370: edge missing in the render at 269 — accepted: thumb wave: body edges 1-3 px off (horizontal thumb, as in scroller-h) [scroller-v]
- geometry: column 370: extra edge in the render at 337 — accepted: disabled cap rim (Open, left cap) [button-disabled@openfile]
- geometry: column 370: extra edge in the render at 351 — accepted: disabled cap rim (Open, left cap) [button-disabled@openfile]
- colour: (215,106) #95a8c3 vs #909fb5, ΔE 2.92 > 2.0 — accepted: browser.arrow: Jaguar 9 rows, ours 7 (focused tint) [parts-containers]
- content: 12 px differ in 257,265,4,4 (extra or missing) — accepted: thumb cap (left) [scroller-h]
- content: 12 px differ in 384,265,6,4 (extra or missing) — accepted: thumb cap (right) [scroller-h]

## Geometry

| Line | Paired (ref→render) | Missing | Extra |
|---|---|---|---|
| row 52 | 14→14 149→149 150→150 357→357 358→358 377→377 378→378 379→379 | [151] | [376] |
| row 106 | 14→14 40→40 211→211 212→212 218→216 422→422 437→437 438→438 | [] | [] |
| row 270 | 14→14 40→40 42→42 47→47 48→49 255→255 256→256 390→390 394→394 395→395 400→400 405→405 406→406 411→411 416→416 417→417 421→421 422→422 437→437 438→438 | [49] | [389] |
| row 308 | 14→14 99→99 103→103 427→427 431→431 | [] | [] |
| row 344 | 14→14 38→38 39→39 180→180 181→181 182→182 272→272 273→273 352→352 353→353 354→354 | [40, 274] | [367] |
| column 30 | 1→1 22→22 23→23 | [] | [] |
| column 150 | 1→1 22→22 23→23 45→45 62→63 77→77 263→263 299→299 300→300 319→319 323→323 333→333 334→334 353→353 354→354 355→355 | [59, 63, 356] | [46] |
| column 230 | 1→1 22→22 23→23 43→43 44→44 63→63 64→64 65→65 77→77 78→78 263→263 299→299 300→300 319→319 323→323 | [] | [] |
| column 370 | 1→1 22→22 23→23 43→43 44→44 63→63 64→64 65→65 77→77 263→263 264→264 265→265 266→269 276→276 277→277 278→278 299→299 300→300 319→319 323→323 335→336 350→350 352→352 | [269] | [337, 351] |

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
| 215,106 | #95a8c3 | #909fb5 | 2.92 |
| 230,150 | #f3f3f3 | #f3f3f3 | 0.00 |
| 430,150 | #fafafa | #fafafa | 0.00 |
| 300,270 (gradient) | #529aec | #5a9de8 | 1.36 |
| 150,270 (gradient) | #f1f1f1 | #f1f1f1 | 0.00 |
| 150,77 | #7c7c7c | #7c7c7c | 0.00 |
| 150,278 | #dddddd | #dddddd | 0.00 |
| 300,310 | #ffffff | #ffffff | 0.00 |
| 100,308 | #b2cee8 | #b1cee7 | 0.20 |
| 110,344 | #ebebeb | #e7e7e7 | 1.21 |
| 400,344 | #f4f4f4 | #f4f4f4 | 0.00 |

## Regions that differ

- 257,265,4,4: 12 px
- 384,265,6,4: 12 px

## Deviations (deliberate)

- masked: window shadow (the WindowServer draws it, Phase 2; WINDOWSERVER-AND-SHELL §5)
- masked: text runs (Noto Sans substitutes for Lucida Grande; baselines placed from the reference and checked on the overlay)
- masked: icons and the padlock (own artwork; refcheck/parts-icons.md)
- browser arrow (row 106, colour (215,106) ΔE 2.92): Jaguar's arrow is 9 rows with a shaded diagonal, ours 7 (parts-containers.md browser.arrow; browser.md)
- horizontal scroller (row 270, column 370 y266, regions 257,265 and 384,265): far socket 1 px, thumb caps (scroller-h.md)
- push buttons (row 344, column 150 y356, column 370 y335-351): cap rim antialiasing and the disabled cap rim (button-regular@shutdownwindow-1.md, button-disabled@openfile.md)
- pop-up caps (openfile column 150 y45-62, row 52 x151/x376; appearance-1 rows 345/420): Jaguar's cap rim is ~1.5-2 px thick around the curves; ours is a 1-px stroke (side-rim shading now measured from openfile column 150). Thickening it at the corners improved cap pixels ~9 % but broke popup@appearance-1's edge check, so it was not kept (popup@appearance-1.md)
