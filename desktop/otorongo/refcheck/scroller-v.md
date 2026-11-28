# refcheck: scroller-v

- Verdict: **FAIL**
- Date: 2026-11-28
- Reference: `filemanager-2`
- Render: git `d5c3163+dirty`
- Size: 643×451
- Differing pixels: 0.02 %
- Bars: ΔE ≤ 2.0 fills, ≤ 3.0 gradients (OKLab ×100); geometry 0 px; regions ≥ 4 px over 48

## Failures

- geometry: row 180: edges moved (617→620)
- geometry: row 180: edges missing in the render at [620]
- geometry: column 617: edges moved (105→106, 106→107, 247→250, 248→251, 381→379)
- geometry: column 617: edges missing in the render at [107, 110, 111, 250, 251, 252]
- geometry: column 617: extra edges in the render at [378]
- geometry: column 621: edges moved (253→251)
- geometry: column 621: edges missing in the render at [379, 380, 381]
- geometry: column 621: extra edges in the render at [106]
- geometry: column 626: edges moved (247→250, 380→377)
- geometry: column 626: edges missing in the render at [108, 111, 246, 250, 251]
- content: 30 px differ in 615,246,12,7 (extra or missing)
- content: 14 px differ in 616,105,4,6 (extra or missing)
- content: 7 px differ in 618,380,7,1 (extra or missing)

## Geometry

| Line | Paired (ref→render) | Missing | Extra |
|---|---|---|---|
| row 300 | 14→14 73→73 74→74 92→92 96→96 100→100 101→101 102→102 104→104 105→105 107→107 108→108 110→110 111→111 112→112 236→236 237→237 248→248 249→249 250→250 251→251 252→252 253→253 254→254 255→255 257→257 264→264 265→265 267→267 269→269 270→270 271→271 272→272 393→393 394→394 397→397 401→401 402→402 423→423 425→425 433→433 434→434 614→614 629→629 | [] | [] |
| row 180 | 14→14 614→614 615→615 616→616 617→620 627→627 628→628 | [620] | [] |
| row 393 | 14→14 76→76 88→88 89→89 94→94 95→95 96→96 105→105 107→107 233→233 234→234 236→236 237→237 239→239 240→240 251→251 272→272 273→273 394→394 395→395 396→396 398→398 403→403 405→405 407→407 408→408 412→412 413→413 414→414 418→418 419→419 420→420 421→421 429→429 434→434 436→436 437→437 614→614 616→616 629→629 | [] | [] |
| row 388 | 14→14 77→77 79→79 85→85 86→86 90→90 95→95 99→99 108→108 110→110 111→111 235→235 236→236 248→248 249→249 250→250 260→260 261→261 273→273 274→274 394→394 395→395 397→397 406→406 408→408 409→409 411→411 414→414 415→415 416→416 436→436 437→437 614→614 616→616 619→619 620→620 623→623 624→624 629→629 | [] | [] |
| column 617 | 1→1 6→6 7→7 8→8 9→9 14→14 15→15 16→16 17→17 22→22 23→23 78→78 79→79 98→98 100→100 105→106 106→107 247→250 248→251 380→380 381→379 396→396 397→397 412→412 413→413 414→414 426→426 427→427 428→428 | [107, 110, 111, 250, 251, 252] | [378] |
| column 621 | 1→1 14→14 22→22 23→23 78→78 79→79 98→98 99→99 100→100 105→105 252→252 253→251 385→385 386→386 391→391 396→396 397→397 402→402 407→407 408→408 412→412 413→413 414→414 422→422 423→423 424→424 426→426 427→427 428→428 | [379, 380, 381] | [106] |
| column 626 | 1→1 2→2 22→22 23→23 78→78 79→79 98→98 99→99 100→100 106→106 107→107 247→250 379→379 380→377 396→396 397→397 412→412 414→414 417→417 418→418 419→419 421→421 422→422 423→423 425→425 426→426 427→427 428→428 | [108, 111, 246, 250, 251] | [] |

## Colour

| Point | Reference | Render | ΔE |
|---|---|---|---|
| 621,300 | #f1f1f1 | #f1f1f1 | 0.00 |
| 616,300 | #c8c8c8 | #c8c8c8 | 0.00 |
| 626,300 | #f9f9f9 | #f9f9f9 | 0.00 |
| 620,180 | #4791e4 | #488bdb | 1.91 |
| 624,180 | #8acfff | #8acbf7 | 1.35 |
| 617,180 | #91bbe7 | #8db5e0 | 1.82 |
| 621,393 | #e1e1e1 | #e1e1e1 | 0.00 |
| 616,393 | #f3f3f3 | #f3f3f3 | 0.00 |

## Regions that differ

- 615,246,12,7: 30 px
- 616,105,4,6: 14 px
- 618,380,7,1: 7 px

## Deviations (deliberate)

- thumb end caps: Jaguar's glassy highlight inside the rounded ends is approximated by a blue deepening; 30 px of the bottom cap and 14 px of the top cap differ by more than 48 levels
- thumb wave: modelled as 8 px light / 8 px dark bands at 3.5 %; Jaguar's is a smooth 16 px wave, so some body edges sit 1-3 px off on scan lines through the thumb
- channel end at the arrows: soft rim modelled radially; one row (y380, 7 px) is lighter than Jaguar's
