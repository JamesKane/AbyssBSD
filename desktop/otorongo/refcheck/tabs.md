# refcheck: tabs

- Verdict: **FAIL**
- Date: 2026-11-28
- Reference: `power-1`
- Render: git `4bb81de+dirty`
- Size: 623×460
- Differing pixels: 0.03 %
- Bars: ΔE ≤ 2.0 fills, ≤ 3.0 gradients (OKLab ×100); geometry 0 px; regions ≥ 4 px over 48

## Failures

- geometry: row 100: extra edges in the render at [306]
- geometry: row 118: extra edges in the render at [32, 592]
- geometry: row 200: edges moved (33→32, 591→592)
- colour: (300,116) #9fcdef vs #93c3e6, ΔE 3.20 > 2.0
- content: 18 px differ in 246,97,1,18 (extra or missing)
- content: 18 px differ in 376,97,1,18 (extra or missing)

## Geometry

| Line | Paired (ref→render) | Missing | Extra |
|---|---|---|---|
| row 100 | 14→14 246→246 247→247 248→248 249→249 301→301 302→302 303→303 304→304 305→305 375→375 376→376 377→377 609→609 | [] | [306] |
| row 118 | 14→14 33→33 591→591 609→609 | [] | [32, 592] |
| row 200 | 14→14 33→32 34→34 590→590 591→592 609→609 | [] | [] |
| column 255 | 1→1 22→22 23→23 66→66 72→72 73→73 78→78 79→79 92→92 93→93 118→118 119→119 120→120 121→121 122→122 123→123 386→386 388→388 389→389 413→413 415→415 419→419 437→437 | [] | [] |
| column 360 | 1→1 22→22 23→23 78→78 79→79 90→90 92→92 93→93 115→115 116→116 118→118 119→119 120→120 121→121 122→122 123→123 386→386 388→388 389→389 437→437 | [] | [] |
| column 300 | 1→1 9→9 10→10 12→12 13→13 15→15 16→16 17→17 18→18 19→19 22→22 23→23 30→30 31→31 42→42 52→52 53→53 54→54 55→55 58→58 59→59 60→60 61→61 65→65 66→66 72→72 73→73 78→78 79→79 92→92 93→93 94→94 103→103 118→118 119→119 120→120 121→121 122→122 123→123 386→386 388→388 389→389 412→412 414→414 415→415 416→416 418→418 419→419 420→420 437→437 | [] | [] |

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

- 246,97,1,18: 18 px
- 376,97,1,18: 18 px

## Deviations (deliberate)

- text: Noto Sans for Lucida Grande; labels masked
- tab widths follow their labels, so with Noto Sans for Lucida Grande the tab strip's ends and the junction between two tabs sit up to a pixel from the reference's (Activity Monitor, `tasks-2`/`-3`, x191-195 and x276-284 at the tab row, x360 at the selected tab's right end); the shapes themselves are the part's recorded ones
- F3 fix round (2026-11-28): the edge columns below the corner radius are sampled
  from timedate-1 (unselected, x288-290 and the free end x519-521) and power-1
  (selected, x245-249 and x300-302); the 6x3 top corners are drawn pixel by pixel
  from display-1 and timedate-1. The junction (x302-306) and corners now match in
  the whole-screen checks (power-1, timedate-1, display-1, keyboard-1).
- the outside shadow columns (x246 left of the selected tab, x376 right of the
  free end) are translucent, so this region check (drawn over the reference)
  counts them twice; the whole-screen power-1 check, drawn on a clean canvas,
  shows no difference there
- pane: symmetric edges and the steeper bottom shadow fixed in F3; one edge pixel
  of the band's edge column and the bottom corner ramps stay within 1-7 levels
  (edge detector flags at x32/x592)
- selected tab's merge into the band: ΔE 3.2 at its right end (x300)
- pane bottom line, references disagree (measured 2026-11-28 at x=60, 140, 300
  in each): power-1 y386, timedate-1 y446 and display-1 y392 are `#959595`;
  keyboard-1 y525 is `#a0a0a0`, and its corner fade (`c3 b2 a8 a4 a1`) and
  the shadow rows below (`b1 bf d7`) are uniformly lighter too. The side
  edges are identical in all four (`… d2 b4`), so this is not a scale or
  gamma difference in the screenshot. `tabpane` keeps `#959595` (three
  references against one); keyboard-1's rows 525-526 differ by 11 levels
  and are accepted on this evidence
