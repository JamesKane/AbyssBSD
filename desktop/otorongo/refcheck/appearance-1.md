# refcheck: appearance-1

- Verdict: **FAIL**
- Date: 2026-11-28
- Reference: `appearance-1`
- Render: git `3b3cb69`
- Size: 623×504
- Differing pixels: 0.14 %
- Bars: ΔE ≤ 2.0 fills, ≤ 3.0 gradients (OKLab ×100); geometry 0 px; regions ≥ 4 px over 48

## Failures

- geometry: row 11: edges moved (579→580, 601→600)
- geometry: row 11: extra edges in the render at [25, 26, 33, 47, 48, 55, 56, 66, 69, 70, 77, 78, 81]
- geometry: row 225: edges moved (249→250, 263→264)
- geometry: row 225: edges missing in the render at [250, 264]
- geometry: row 246: edges moved (248→249, 249→250, 250→251, 264→261)
- geometry: row 345: extra edges in the render at [251]
- geometry: row 420: extra edges in the render at [484]
- geometry: column 30: edges moved (6→7, 7→8, 20→22, 22→23)
- geometry: column 30: edges missing in the render at [8, 23]
- geometry: column 30: extra edges in the render at [3, 15]
- geometry: column 256: extra edges in the render at [242, 275]
- colour: (300,200) #8a8a8a vs #b3b3b3, ΔE 13.33 > 2.0
- colour: (300,319) #858585 vs #b3b3b3, ΔE 15.00 > 2.0
- colour: (256,246) #001023 vs #010102, ΔE 10.90 > 2.0
- content: 138 px differ in 67,4,13,14 (extra or missing)
- content: 49 px differ in 45,6,13,12 (extra or missing)
- content: 33 px differ in 23,7,13,11 (extra or missing)
- content: 5 px differ in 47,4,3,3 (extra or missing)
- content: 5 px differ in 53,4,3,3 (extra or missing)

## Geometry

| Line | Paired (ref→render) | Missing | Extra |
|---|---|---|---|
| row 11 | 14→14 22→22 23→23 24→24 34→34 35→35 36→36 37→37 44→44 45→45 46→46 57→57 58→58 59→59 67→67 68→68 79→79 80→80 579→580 581→581 599→599 601→600 | [] | [25, 26, 33, 47, 48, 55, 56, 66, 69, 70, 77, 78, 81] |
| row 105 | 14→14 248→248 249→249 250→250 364→364 365→365 384→384 385→385 386→386 | [] | [] |
| row 225 | 14→14 248→248 249→250 262→262 263→264 | [250, 264] | [] |
| row 246 | 14→14 248→249 249→250 250→251 254→254 255→255 257→257 258→258 262→262 263→263 264→261 | [] | [] |
| row 345 | 14→14 250→250 252→252 318→318 319→319 338→338 339→339 340→340 | [] | [251] |
| row 420 | 14→14 250→250 252→252 465→465 466→466 485→485 486→486 487→487 | [] | [484] |
| column 30 | 1→1 4→4 5→5 6→7 7→8 16→16 17→17 18→18 19→19 20→22 22→23 78→78 79→79 200→200 201→201 319→319 320→320 396→396 397→397 | [8, 23] | [3, 15] |
| column 256 | 1→1 22→22 23→23 78→78 79→79 95→95 96→96 115→115 116→116 117→117 151→151 152→152 171→171 172→172 173→173 200→200 201→201 217→217 218→218 231→231 232→232 233→233 238→238 239→239 243→243 244→244 247→247 248→248 249→249 252→252 253→253 254→254 271→271 272→272 276→276 277→277 280→280 281→281 282→282 285→285 286→286 287→287 292→292 293→293 306→306 307→307 308→308 319→319 320→320 334→334 335→335 354→354 355→355 356→356 362→362 363→363 382→382 383→383 384→384 396→396 397→397 411→411 412→412 431→431 432→432 433→433 | [] | [242, 275] |
| column 300 | 1→1 22→22 23→23 78→78 79→79 95→95 96→96 115→115 116→116 117→117 151→151 152→152 171→171 172→172 173→173 200→200 201→201 319→319 320→320 334→334 335→335 354→354 355→355 356→356 362→362 363→363 382→382 383→383 384→384 396→396 397→397 411→411 412→412 431→431 432→432 433→433 | [] | [] |
| column 378 | 1→1 22→22 23→23 78→78 79→79 95→95 96→96 115→115 116→116 117→117 151→151 152→152 171→171 172→172 173→173 200→200 201→201 319→319 320→320 396→396 397→397 411→411 412→412 431→431 432→432 433→433 443→443 444→444 463→463 464→464 465→465 | [] | [] |

## Colour

| Point | Reference | Render | ΔE |
|---|---|---|---|
| 300,1 | #ffffff | #fbfbfb | 1.19 |
| 300,11 | #b6b6b6 | #cdcdcd | 7.20 |
| 300,22 | #7f7f7f | #7f7f7f | 0.00 |
| 300,30 | #d1d1d1 | #e9e9e9 | 7.33 |
| 300,78 | #a3a3a3 | #a3a3a3 | 0.00 |
| 40,150 | #eeeeee | #eeeeee | 0.00 |
| 40,151 | #e6e6e6 | #e6e6e6 | 0.00 |
| 40,153 | #ffffff | #ffffff | 0.00 |
| 300,200 | #8a8a8a | #b3b3b3 | 13.33 |
| 300,319 | #858585 | #b3b3b3 | 15.00 |
| 256,225 | #f1f1f1 | #f0f0f0 | 0.30 |
| 256,246 | #001023 | #010102 | 10.90 |
| 300,105 | #e6e6e6 | #e6e6e6 | 0.00 |
| 378,105 (gradient) | #6bb0f6 | #6bb0f6 | 0.00 |
| 300,420 | #e1e1e1 | #262626 | 64.11 |

## Regions that differ

- 67,4,13,14: 138 px
- 45,6,13,12: 49 px
- 23,7,13,11: 33 px
- 47,4,3,3: 5 px
- 53,4,3,3: 5 px

## Deviations (deliberate)

- pane separators (y200, 319, 396) are about 42 % black over the pinstripe (#8a8a8a on #eeeeee rows, #858585 on #e6e6e6 rows); rule, verified on menu-1's Show All grid, is about 22 % (#b3b3b3): the theme needs a pane-separator variant (part-level, rule)
- traffic lights: procedural gel colours (known, gadget.* records); the drops are 14 px tall here (rows 4-17) as in aboutgui, against 13 px in filemanager-2 (part-level, gadget.*)
- toolbar pill: end caps 1 px (known, gadget.pill); the pill is pixel-identical in menu-1 and appearance-1
- radios: rim and dot antialiasing 1-3 px off on the mid rows (known for on, refcheck/radio-on@appearance-1.md; seen here on off too), and the on dot is slightly blue in the reference (#001023 vs #010102)
- pop-ups: the cap's right-end and left-end antialiasing within 1 px
- masked: title, labels, small explanatory text and pop-up contents (substitute font), the pop-ups' colour swatches, toolbar icons (Apple artwork; Otorongo's own icons), window shadow (WindowServer, Phase 2)
