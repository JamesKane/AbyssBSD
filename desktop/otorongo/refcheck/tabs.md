# refcheck: tabs

- Verdict: **FAIL**
- Date: 2026-11-28
- Reference: `power-1`
- Render: git `2c37412+dirty`
- Size: 623×460
- Differing pixels: 0.05 %
- Bars: ΔE ≤ 2.0 fills, ≤ 3.0 gradients (OKLab ×100); geometry 0 px; regions ≥ 4 px over 48

## Failures

- geometry: row 100: edges moved (301→302, 302→303, 303→304)
- geometry: row 100: edges missing in the render at [249, 304, 305]
- geometry: row 118: extra edges in the render at [32, 592]
- geometry: row 200: edges moved (33→32, 591→592)
- geometry: column 300: edges missing in the render at [94, 103]
- colour: (300,116) #9fcdef vs #93c3e6, ΔE 3.20 > 2.0
- content: 27 px differ in 302,93,5,22 (extra or missing)
- content: 10 px differ in 247,106,1,10 (extra or missing)
- content: 10 px differ in 302,106,1,10 (extra or missing)
- content: 4 px differ in 248,92,3,2 (extra or missing)
- content: 4 px differ in 299,92,3,2 (extra or missing)
- content: 4 px differ in 33,118,1,4 (extra or missing)
- content: 4 px differ in 590,118,1,4 (extra or missing)

## Geometry

| Line | Paired (ref→render) | Missing | Extra |
|---|---|---|---|
| row 100 | 14→14 246→246 247→247 248→248 301→302 302→303 303→304 375→375 376→376 377→377 609→609 | [249, 304, 305] | [] |
| row 118 | 14→14 33→33 591→591 609→609 | [] | [32, 592] |
| row 200 | 14→14 33→32 34→34 590→590 591→592 609→609 | [] | [] |
| column 255 | 1→1 22→22 23→23 66→66 72→72 73→73 78→78 79→79 92→92 93→93 118→118 119→119 120→120 121→121 122→122 123→123 386→386 388→388 389→389 413→413 415→415 419→419 437→437 | [] | [] |
| column 360 | 1→1 22→22 23→23 78→78 79→79 90→90 92→92 93→93 115→115 116→116 118→118 119→119 120→120 121→121 122→122 123→123 386→386 388→388 389→389 437→437 | [] | [] |
| column 300 | 1→1 9→9 10→10 12→12 13→13 15→15 16→16 17→17 18→18 19→19 22→22 23→23 30→30 31→31 42→42 52→52 53→53 54→54 55→55 58→58 59→59 60→60 61→61 65→65 66→66 72→72 73→73 78→78 79→79 92→92 93→93 118→118 119→119 120→120 121→121 122→122 123→123 386→386 388→388 389→389 412→412 414→414 415→415 416→416 418→418 419→419 420→420 437→437 | [94, 103] | [] |

## Colour

| Point | Reference | Render | ΔE |
|---|---|---|---|
| 300,118 | #77aeeb | #77aeeb | 0.00 |
| 300,116 | #9fcdef | #93c3e6 | 3.20 |
| 300,371 | #ffffff | #ffffff | 0.00 |
| 300,373 | #eaeaea | #eaeaea | 0.00 |
| 255,100 | #94bfeb | #94bfeb | 0.00 |
| 255,110 | #98d0ff | #98d0ff | 0.00 |
| 360,96 | #ededed | #ededed | 0.00 |
| 360,112 | #ffffff | #fefefe | 0.30 |
| 33,200 | #b4b4b4 | #b5b5b5 | 0.32 |
| 590,200 | #b4b4b4 | #b5b5b5 | 0.32 |
| 300,386 | #959595 | #959595 | 0.00 |

## Regions that differ

- 302,93,5,22: 27 px
- 247,106,1,10: 10 px
- 302,106,1,10: 10 px
- 248,92,3,2: 4 px
- 299,92,3,2: 4 px
- 33,118,1,4: 4 px
- 590,118,1,4: 4 px

## Deviations (deliberate)

- text: Noto Sans for Lucida Grande; labels masked
- tab junction: Jaguar's unselected tab beside the selected one has a darker double left edge (#666666 #7e7e7e, the selected tab's shadow); ours is symmetric (27 px at x302-306)
- corners and the lower part of the selected tab's left border differ in antialiasing (4-10 px each)
- pane shadow 1 px too strong just outside the rims (edges at x32/x592 instead of x33/x591)
- selected tab's merge into the band: ΔE 3.2 at its right end (x300)
