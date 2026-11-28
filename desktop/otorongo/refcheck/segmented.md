# refcheck: segmented

- Verdict: **FAIL**
- Date: 2026-11-28
- Reference: `filemanager-2`
- Render: git `2c37412+dirty`
- Size: 643×451
- Differing pixels: 0.00 %
- Bars: ΔE ≤ 2.0 fills, ≤ 3.0 gradients (OKLab ×100); geometry 0 px; regions ≥ 4 px over 48

## Failures

- geometry: row 45: edges missing in the render at [146]
- geometry: row 45: extra edges in the render at [130, 198]
- geometry: row 37: edges moved (196→199)
- geometry: row 37: edges missing in the render at [131, 198, 199]
- content: 5 px differ in 129,35,3,3 (extra or missing)

## Geometry

| Line | Paired (ref→render) | Missing | Extra |
|---|---|---|---|
| row 45 | 14→14 31→31 32→32 33→33 36→36 37→37 38→38 39→39 40→40 44→44 51→51 53→53 80→80 82→82 94→94 96→96 100→100 102→102 127→127 128→128 129→129 152→152 174→174 175→175 199→199 243→243 244→244 245→245 246→246 254→254 264→264 265→265 266→266 267→267 302→302 303→303 308→308 309→309 314→314 315→315 321→321 322→322 355→355 356→356 357→357 377→377 421→421 422→422 424→424 425→425 426→426 427→427 428→428 429→429 430→430 431→431 433→433 434→434 435→435 436→436 437→437 438→438 439→439 440→440 441→441 442→442 443→443 444→444 445→445 446→446 447→447 448→448 449→449 450→450 451→451 453→453 487→487 488→488 606→606 607→607 629→629 | [146] | [130, 198] |
| row 37 | 14→14 33→33 35→35 36→36 48→48 49→49 51→51 82→82 100→100 127→127 128→128 130→130 152→152 174→174 175→175 196→199 243→243 244→244 245→245 246→246 249→249 264→264 265→265 266→266 267→267 304→304 305→305 306→306 307→307 308→308 310→310 311→311 313→313 314→314 316→316 317→317 318→318 319→319 321→321 322→322 354→354 355→355 356→356 365→365 366→366 367→367 368→368 369→369 377→377 379→379 432→432 433→433 434→434 435→435 437→437 438→438 441→441 489→489 490→490 491→491 492→492 602→602 603→603 604→604 605→605 629→629 | [131, 198, 199] | [] |
| column 147 | 1→1 22→22 23→23 34→34 35→35 54→54 78→78 79→79 98→98 99→99 158→158 159→159 160→160 161→161 164→164 165→165 167→167 413→413 428→428 | [] | [] |
| column 178 | 1→1 22→22 23→23 34→34 35→35 54→54 78→78 79→79 98→98 99→99 413→413 428→428 | [] | [] |
| column 151 | 1→1 22→22 23→23 34→34 35→35 54→54 65→65 66→66 67→67 68→68 78→78 79→79 98→98 99→99 413→413 428→428 | [] | [] |

## Colour

| Point | Reference | Render | ΔE |
|---|---|---|---|
| 147,37 | #b3cee9 | #b3cee9 | 0.00 |
| 147,45 | #95c8fd | #95c8fd | 0.00 |
| 147,52 | #bff9ff | #bff9ff | 0.00 |
| 178,37 | #eaeaea | #eaeaea | 0.00 |
| 178,45 | #e0e0e0 | #e0e0e0 | 0.00 |
| 178,52 | #ffffff | #ffffff | 0.00 |
| 151,45 | #bababa | #bababa | 0.00 |
| 160,34 | #a3a3a3 | #a2a2a2 | 0.32 |
| 160,54 | #6c6c6c | #6d6d6d | 0.35 |

## Regions that differ

- 129,35,3,3: 5 px

## Deviations (deliberate)

- segment icons masked: they are the toolbar item's images, not the control's (the remaining edge at x146 is the icon)
- right end: Jaguar's rounding is softer and its edge reaches x198 near the bottom; ours is a 4.5 px rounded rect ending at x197
- top-left corner: 5 px of antialiasing differ
- shadow rows (y55-56) masked here and checked over white (segmented.frame samples at rows 21-22 pass)
