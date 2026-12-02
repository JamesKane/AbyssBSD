# Metrics: containers and Finder (P1.18 input, group G3)

Read with `tools/survey/refpx.py` and the scratch helpers (pixel rows and
columns of the cached Guidebook Gallery images). Coordinates are image pixels,
top-left origin. "Profile" means one colour per pixel across the part, read
along the line given; the draw lists put a gradient stop at each pixel centre.

## Scrollers (filemanager-2, openfile, display-1)

| Figure | Value | Read at |
|---|---|---|
| Scroller width | 15 px | filemanager-2 x614-628; openfile y263-277 |
| Channel profile | `b8 c0 c8 d3 db e4 eb f1 f6 fa fb fc f9 f4 ef` | filemanager-2 row 300; identical to openfile column 248 |
| Channel far end | light cap 7 px (arrow-box profile), then a socket of radius ≈ 8.5 centred 15.5 px from the end | openfile x41-56 (fitted to the dark arc's x on rows 264, 270, 276) |
| Channel end at the arrows | shallow socket, radius ≈ 7.25, lowest point on the channel's last row | filemanager-2 y373-380 (arc x at cols 616, 620, 627) |
| Arrow box | 15 px + 1 px line (divider under the first, end line under the last) | filemanager-2 y381-395 / 396 / 397-411 / 412; openfile x390-404 / 405 / 406-420 / 421 |
| Arrow box profile | `bb d2 f3 f8 f9 fa f6 e1 e8 ed f4 fc fe fa ef` | filemanager-2 row 393 |
| Divider profile | `a5 b0 bf b7 b2 af ad 9e a4 aa b5 c4 cf db db` | filemanager-2 row 396 |
| End line profile | `af aa bc b3 ae af b7 bd c2 c8 ce d3 d6 d3 ca` | filemanager-2 rows 99 and 412 (the same) |
| Arrow glyph | #434343 triangle 7 wide x 5 tall; up: tip y386, base y390 (x618-624) | filemanager-2; left/right likewise (openfile) |
| Thumb | blue pill 13 px across inside a grey shadow ring; mean profile `ab 0039b3 77a2de 92bbe7 8eb9e8 85b5e8 4a90e2 5da2ef 6fb2fe 80c4ff 8ed2ff 9ae0ff 92d5ff 5c 5c ab` | filemanager-2 rows 117-132 averaged |
| Thumb wave | period 16 px, about ±12 levels (e.g. x620 4a91e3 … 579be7 … 3b87e0) | filemanager-2 x620 y117-132 |
| Thumb ends | deepen to saturated blue over ≈ 6 px | filemanager-2 y106-111, y245-251 |
| Disabled (empty) channel | `d4 d9 de e5 e9 ef f3 f7 fa fc fd fd fb f8 f5`, no thumb, no arrows | display-1 x248-262 (also filemanager-7 x204-218) |

## Progress bar (copying-1/2: emulator-rendered)

| Figure | Value | Read at |
|---|---|---|
| Bar height | 16 px (y255-270) | copying-1/2 |
| Track profile | `a3 d2 e3 e7 e7 de d9 de e3 e9 f0 f4 f6 f7 f8 ce` | copying-1 x300 |
| Fill profile | `2250b8 5c87d0 82abde 8cb6e3 89b4e4 81afe4 68a0e2 4b90e0 418ce4 4a96f0 58a5fd 60aeff 6dbbff 77c6ff 7ac8ff 77c0ff` | copying-2 x280 |
| Fill wave | period 16, light band starting 3 px into the bar | copying-2 row 265, x282-299 |
| Shadow below | rows `af c0 dd` on the f9/f7 pinstripe (alpha ≈ 0.30, 0.25, 0.11) | copying-1 y271-273 |
| End shading | 2 px each side, alpha ≈ 0.035 then 0.11 | copying-2 x277-278, x678-679 |
| Barber pole | **not in the gallery** | — |

## Tabs (power-1)

| Figure | Value | Read at |
|---|---|---|
| Tab height | 23 px (y92-114) | power-1 |
| Corner radius | ≈ 3 px (border reaches x249 on the top row) | power-1 x246-250, y92-95 |
| Selected profile | `0024b2 e2ecf9 cbdff4 b8d3f0 accded a3c7ec 9ec5ec 9ac1eb 94bfeb 91beea 8fbdeb 69a8e8 71adeb 76b1ee 7fb8f4 85bef9 8cc6ff 93caff 98d0ff a0d8ff a7deff abe2ff b2eaff` | power-1 x255 |
| Unselected profile | `7e fc f6 f2 ed eb e9 e8 e6 e6 e6 db df e2 e5 ea ef f3 f7 fb fe ff ff` | power-1 x368 |
| Selected border / sides | #0026b2 border; inner shading #448ed9, #81b3e7 (2 px) | power-1 row 100, x247-249 and x300-302 |
| Pane band | `0f56af a3c2e4 b8d3ef 77aeeb 97ccff bcf1ff 6c6c6c b6b6b6` (8 rows) | power-1 y115-122 |
| Band under the selected tab | `b8eeff aedbf3` (rows 115-116) | power-1 x255 |
| Pane pinstripe | `ff f1 ea f1`, white on rows 0 mod 4 from the band's top | power-1 x300 y370-373 |
| Pane rims | left x33, right x590 (≈ 25 % black over the pinstripe), bottom y386 #959595 | power-1 rows 200, 123; column 300 |
| Pane outer shadow | ≈ 4 px soft, darker below (`ab c5` under the bottom rim) | power-1 x29-32, x591-594, y387-388 |

## Lists (tasks-1, display-1, filemanager-3/5/7, openfile)

| Figure | Value | Read at |
|---|---|---|
| Header | 17 px incl. borders: top #a0a0a0, body `ff f9 f4 f2 f1 f0 f0 ea ef f1 f4 f8 fc fd ff`, bottom #b2b2b2 | tasks-1 x50 y71-87 |
| Sorted header | top #004ec1, body `d0e2f5 afcfee 98c1e9 8ebbe8 8dbcea 8ab9e8 86baed 68a9ea 75b1ee 80bdf8 8ac5ff 91ccff 9cd7ff a9e8ff bbfcff`, bottom #6693c0; side columns a blue gradient | filemanager-3 x50, x14 |
| Header divider | `cc c7 c3 c2 c1 c0 c0 ba be c2 c2 c6 c7 cc cc` | tasks-1 x177 |
| Header corner | header cell inside a #828282 box, 16 px | tasks-1 x503-518 |
| Row pitch | 18 px (19 for the first selected row in display-1, which includes the top intercell row) | tasks-1 rules at y93, 111, 129; display-1 y175-193 |
| Stripes | none in Jaguar's standard lists | tasks-1, display-1, filemanager-3 |
| Header titles | centred in a table's columns; at the left in the Finder's | tasks-1 y79; filemanager-3 y107 |
| Finder row pitch | 19 px | filemanager-3 rows from y116 |
| Outline triangle | 11 x 11 box at 9 px into the column, centred in the row; #737373, antialiased; closed x24-32 y158-168, open x23-33 y160-168 | filemanager-3, filemanager-4 |
| Outline cell | the icon starts about 32 px into the column; the Finder indents 24 px a level | filemanager-3 x46; filemanager-4 x46, x70 |
| Sort triangle | 9 x 7, black to 50 %, its box 13 px from the column's end and 3 px down the header | filemanager-3 x331-339 y102-108 |
| Frame | top #7c7c7c, sides #c3c3c3, bottom #dddddd | display-1 y174, x68/x263, y357 |
| Unfocused selection | #d4d4d4 | display-1 y175-193 |
| Browser selection | focused column #bfd8fa; path in columns to the left #d0d0d0 | filemanager-7, filemanager-5, openfile |
| Browser arrow | 7 x 7; on selected rows #737373 with #4f4f4f left edge; else #c0c0c0 / #868686 | filemanager-7 x193-199 |
| Browser grip | two 7 px lines #797979 and #7e7e7e, 6 and 9 px into the 15 px channel, ending 4 px above its bottom | filemanager-7 x210/x213 y402-408 |

## Finder window (filemanager-2)

| Figure | Value | Read at |
|---|---|---|
| Toolbar band | y23-77 (55 rows) + #a3a3a3 line at y78 | x300 |
| Status band | y79-97 + #a3a3a3 line at y98 | x300 |
| Toolbar pinstripe | `fa ff fa e9`, white on rows 24 + 4k (both bands share the phase) | x300 |
| Toolbar separator | 1 px black dots every 3 px, y26-74 | x213 |
| Round buttons | 21 px; ring #474747 (Back), #9c9c9c (Forward disabled); interior `f0 f7 f4 ed e5 e1 de … e8 f8 fd ff ff ff f4` | Back x30-52 y32-54, column x41 |
| Back glyph | arrowhead tip x35, base x39 (7 tall), dots 3 px centred x42 and x47, row 43 | rows 40-46 |
| Segmented control | x128-197, y34-54 (21 px) + 2 shadow rows (`bd`, `f0`); segments 23/22/23 px, dividers x151, x174 | row 36, columns 147/178/151 |
| Segment profiles | selected `9ebfe0 b9d0ea b3cee9 a1c1e4 82b0de 75a8df 75a8df 7aaee4 85b8f0 8cbff6 95c8fd 9cd0fb a2d5fa a7dbfa aee1fb b4e9fd b9f0fe bff9ff bcf5ff`; unselected `de e9 ea e7 df d6 d2 d7 db dd e0 e1 e4 e8 ed f7 fd ff ff` | x147, x178, y35-53 |
| Segment borders | top #a3a3a3 (#1256a8 over the selected), bottom #6c6c6c, divider top #747474 | rows 34, 54 |

## Fix round F3 additions (2026-11-28)

| Figure | Value | Read at |
|---|---|---|
| Tab pane rect convention | edge lines at x+4 and x+w−6, band top at y, bottom line at y+h−5 | power-1 (x33/x590, y115, y386) |
| Tab pane edges | symmetric: `#b4b4b4` line, outer ramp `d2 e1 e9 ec` on both sides | power-1 row 250; timedate-1 row 300 |
| Tab pane band | spans x+5..x+w−7; end columns `0f56b1 3072c0 5792d5 7bb1ec 9bceff b8ecff 6c6c6c b6b6b6` | power-1 x34/x589 y115-122 |
| Band edge columns | translucent over the window (they vary by reference: `ce ca d0 bc …` power-1, `e5 ca bb bc …` timedate-1/display-1) | four tabbed panes |
| Pane bottom line | `#959595`, fading into the corners over 6 px (`c9 b6 a6 9c 99 96`) | power-1 y386 x33-38 |
| Pane bottom shadow | alpha 0.26, 0.17, 0.09, 0.05, 0.02 in the rows below the line | power-1 x300 y387-391 |
| Tab edge columns | unselected: `#666666`-ish border at the left, two shaded columns at each side, a 1 px shadow column outside a free right end; selected: blue gradient border `0022b1 → 2192ff`, a left outside shadow up to 0.34 | timedate-1 x288-290, x519-521; power-1 x245-249, x300-302 |
| Scroll track ends | rim `#898989` at the centre, then a 13-row ramp (alpha 0.43, 0.30, 0.19, 0.145, 0.11, 0.095, 0.07, 0.054, 0.033, 0.02, 0.012, 0.008) | font-1 x123 y55-66, y141-152 |
| Browser arrow, focused selection | body `#8fa2bc`, bar `#647183` on `#bfd8fa` | openfile x211-217 y101-109 |
