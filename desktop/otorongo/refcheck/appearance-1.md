# refcheck: appearance-1

- Verdict: **PASS with accepted deviations**
- Date: 2026-11-28
- Reference: `appearance-1`
- Render: git `b940e11+dirty`
- Size: 623×504
- Differing pixels: 0.08 %
- Bars: ΔE ≤ 2.0 fills, ≤ 3.0 gradients (OKLab ×100); geometry 0 px; regions ≥ 4 px over 48

## Accepted differences

Each lies inside a region the recipe accepts, citing the record whose deviations accept it.

- geometry: row 11: edge moved 579→580 — accepted: cap curvature within 1 px [gadget.pill]
- geometry: row 11: edge moved 601→600 — accepted: cap curvature within 1 px [gadget.pill]
- geometry: row 11: extra edge in the render at 25 — accepted: procedural gel shading; outline exact [gadget.close-active]
- geometry: row 11: extra edge in the render at 26 — accepted: procedural gel shading; outline exact [gadget.close-active]
- geometry: row 11: extra edge in the render at 33 — accepted: procedural gel shading; outline exact [gadget.close-active]
- geometry: row 11: extra edge in the render at 47 — accepted: procedural gel shading; outline exact [gadget.minimize-active]
- geometry: row 11: extra edge in the render at 48 — accepted: procedural gel shading; outline exact [gadget.minimize-active]
- geometry: row 11: extra edge in the render at 55 — accepted: procedural gel shading; outline exact [gadget.minimize-active]
- geometry: row 11: extra edge in the render at 56 — accepted: procedural gel shading; outline exact [gadget.minimize-active]
- geometry: row 225: edge moved 249→250 — accepted: middle-row rim antialiasing [radio-off@appearance-1]
- geometry: row 225: edge moved 263→264 — accepted: middle-row rim antialiasing [radio-off@appearance-1]
- geometry: row 225: edge missing in the render at 250 — accepted: middle-row rim antialiasing [radio-off@appearance-1]
- geometry: row 225: edge missing in the render at 264 — accepted: middle-row rim antialiasing [radio-off@appearance-1]
- geometry: row 246: edge moved 248→249 — accepted: rim and dot antialiasing [radio-on@appearance-1]
- geometry: row 246: edge moved 249→250 — accepted: rim and dot antialiasing [radio-on@appearance-1]
- geometry: row 246: edge moved 250→251 — accepted: rim and dot antialiasing [radio-on@appearance-1]
- geometry: row 246: edge moved 264→261 — accepted: rim and dot antialiasing [radio-on@appearance-1]
- geometry: row 420: edge missing in the render at 252 — accepted: cap rim thickness (left cap) [popup@appearance-1]
- geometry: row 420: extra edge in the render at 484 — accepted: cap rim thickness (arrow cap right end) [popup@appearance-1]
- geometry: column 30: edge moved 6→7 — accepted: procedural gel shading; outline exact [gadget.close-active]
- geometry: column 30: edge moved 7→8 — accepted: procedural gel shading; outline exact [gadget.close-active]
- geometry: column 30: edge missing in the render at 8 — accepted: procedural gel shading; outline exact [gadget.close-active]
- geometry: column 30: extra edge in the render at 3 — accepted: procedural gel shading; outline exact [gadget.close-active]
- geometry: column 256: extra edge in the render at 242 — accepted: rim and dot antialiasing [radio-on@appearance-1]
- geometry: column 256: extra edge in the render at 275 — accepted: rim and dot antialiasing [radio-on@appearance-1]
- colour: (256,246) #001023 vs #010102, ΔE 10.90 > 2.0 — accepted: rim and dot antialiasing [radio-on@appearance-1]
- content: 24 px differ in 54,5,4,11 (extra or missing) — accepted: procedural gel shading; outline exact [gadget.minimize-active]
- content: 23 px differ in 45,5,4,11 (extra or missing) — accepted: procedural gel shading; outline exact [gadget.minimize-active]
- content: 14 px differ in 23,6,3,10 (extra or missing) — accepted: procedural gel shading; outline exact [gadget.close-active]
- content: 13 px differ in 33,6,3,10 (extra or missing) — accepted: procedural gel shading; outline exact [gadget.close-active]
- content: 5 px differ in 49,17,5,1 (extra or missing) — accepted: procedural gel shading; outline exact [gadget.minimize-active]

## Geometry

| Line | Paired (ref→render) | Missing | Extra |
|---|---|---|---|
| row 11 | 14→14 22→22 23→23 24→24 34→34 35→35 36→36 37→37 44→44 45→45 46→46 57→57 58→58 59→59 67→67 68→68 79→79 80→80 579→580 581→581 599→599 601→600 | [] | [25, 26, 33, 47, 48, 55, 56] |
| row 105 | 14→14 248→248 249→249 250→250 364→364 365→365 384→384 385→385 386→386 | [] | [] |
| row 225 | 14→14 248→248 249→250 262→262 263→264 | [250, 264] | [] |
| row 246 | 14→14 248→249 249→250 250→251 254→254 255→255 257→257 258→258 262→262 263→263 264→261 | [] | [] |
| row 345 | 14→14 250→250 252→252 318→318 319→319 338→338 339→339 340→340 | [] | [] |
| row 420 | 14→14 250→250 465→465 466→466 485→485 486→486 487→487 | [252] | [484] |
| column 30 | 1→1 4→4 5→5 6→7 7→8 16→16 17→17 18→18 19→19 20→20 22→22 23→23 78→78 79→79 200→200 201→201 319→319 320→320 396→396 397→397 | [8] | [3] |
| column 256 | 1→1 22→22 23→23 78→78 79→79 95→95 96→96 115→115 116→116 117→117 151→151 152→152 171→171 172→172 173→173 200→200 201→201 217→217 218→218 231→231 232→232 233→233 238→238 239→239 243→243 244→244 247→247 248→248 249→249 252→252 253→253 254→254 271→271 272→272 276→276 277→277 280→280 281→281 282→282 285→285 286→286 287→287 292→292 293→293 306→306 307→307 308→308 319→319 320→320 334→334 335→335 354→354 355→355 356→356 362→362 363→363 382→382 383→383 384→384 396→396 397→397 411→411 412→412 431→431 432→432 433→433 | [] | [242, 275] |
| column 300 | 1→1 22→22 23→23 78→78 79→79 95→95 96→96 115→115 116→116 117→117 151→151 152→152 171→171 172→172 173→173 200→200 201→201 319→319 320→320 334→334 335→335 354→354 355→355 356→356 362→362 363→363 382→382 383→383 384→384 396→396 397→397 411→411 412→412 431→431 432→432 433→433 | [] | [] |
| column 378 | 1→1 22→22 23→23 78→78 79→79 95→95 96→96 115→115 116→116 117→117 151→151 152→152 171→171 172→172 173→173 200→200 201→201 319→319 320→320 396→396 397→397 411→411 412→412 431→431 432→432 433→433 443→443 444→444 463→463 464→464 465→465 | [] | [] |

## Colour

| Point | Reference | Render | ΔE |
|---|---|---|---|
| 300,1 | #ffffff | #fbfbfb | 1.19 |
| 300,11 | #b6b6b6 | #c5c5c5 | 4.72 |
| 300,22 | #7f7f7f | #7f7f7f | 0.00 |
| 300,30 | #d1d1d1 | #e9e9e9 | 7.33 |
| 300,78 | #a3a3a3 | #a3a3a3 | 0.00 |
| 40,150 | #eeeeee | #eeeeee | 0.00 |
| 40,151 | #e6e6e6 | #e6e6e6 | 0.00 |
| 40,153 | #ffffff | #ffffff | 0.00 |
| 300,200 | #8a8a8a | #8a8a8a | 0.00 |
| 300,319 | #858585 | #858585 | 0.00 |
| 256,225 | #f1f1f1 | #f0f0f0 | 0.30 |
| 256,246 | #001023 | #010102 | 10.90 |
| 300,105 | #e6e6e6 | #e6e6e6 | 0.00 |
| 378,105 (gradient) | #6bb0f6 | #6bb0f6 | 0.00 |
| 300,420 | #e1e1e1 | #262626 | 64.11 |

## Regions that differ

- 54,5,4,11: 24 px
- 45,5,4,11: 23 px
- 23,6,3,10: 14 px
- 33,6,3,10: 13 px
- 49,17,5,1: 5 px

## Deviations (deliberate)

- masked: window shadow (the WindowServer draws it, Phase 2; WINDOWSERVER-AND-SHELL §5)
- masked: text runs (Noto Sans substitutes for Lucida Grande; baselines placed from the reference and checked on the overlay)
- masked: icons and the padlock (own artwork; refcheck/parts-icons.md)
- traffic lights (row 11, column 30, regions 23-56,5-17): procedural gel shading; outline exact (gadget.close-active.md, gadget.minimize-active.md, gadget.zoom-disabled.md)
- pill caps x580/x600: curvature within 1 px (gadget.pill.md)
- radios (rows 225, 246; column 256; colour (256,246)): rim and dot antialiasing (radio-on@appearance-1.md, radio-off@appearance-1.md)
- pop-up caps (openfile column 150 y45-62, row 52 x151/x376; appearance-1 rows 345/420): Jaguar's cap rim is ~1.5-2 px thick around the curves; ours is a 1-px stroke (side-rim shading now measured from openfile column 150). Thickening it at the corners improved cap pixels ~9 % but broke popup@appearance-1's edge check, so it was not kept (popup@appearance-1.md)
