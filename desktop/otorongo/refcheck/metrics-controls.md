# Metrics: controls (P1.18 input, group G2)

- Date: 2026-11-28
- Read with `tools/survey/refpx.py` (`row`, `col`, `crop`) and a hex pixel-grid dump of the cached Guidebook Gallery 10.2 images (1×, Aqua Blue). Coordinates are image pixels with a top-left origin; "rel" means relative to the crop given in [parts-controls.md](parts-controls.md).
- These are measurements, written into `controls.dl` as data (row profiles, sizes and colours). They are not traced artwork. A "row profile" has one colour per pixel row, and the list puts a gradient stop at each row's centre.
- Translucent figures (shadows, disabled alphas) were read by rendering over black and over white, then by solving against the reference's two pinstripe colours on adjacent rows.

## Push button

| Figure | Value | Read at |
|---|---|---|
| Height | 21-px body plus 2 shadow rows (23 in all); 1-px shadow each side | power-1 x504 y311–333; shutdownwindow-1 x263 y115–137 |
| Shape | capsule, radius 10.5 | power-1 rows 311–331, the end columns |
| Body profile (rows 1–19 rel) | `f5 f2 ef ea e9 e9 e0 e3 e8 ea ef f3 f6 fd ff ff`, with a dip at rows 7–9 | power-1 x504; shutdownwindow-1 x263 (the same to within 2 levels) |
| Rim | top `#6f6f6f`; the sides lighten to `#a8a8a8` at mid-height; bottom row black α 0.64 | power-1 x504 rows 311, 321, 331 |
| Shadow rows | α 0.205 (row 22 rel) and 0.045 (row 23 rel); sides α 0.205 | shutdownwindow-1 x263 y136–137, x248 |
| Side shading | 12 px in from each end, black α 0.20 at the rim down to 0 | power-1 row 321, x445–457 |
| Texture | an 8-px horizontal pattern of ±3 levels inside the bitmap; not reproduced (the profile uses its mean) | power-1 row 318 |
| Label | Lucida Grande 13, black, centred; ink rows 5–14, baseline row 15 rel | power-1 "Screen Effects…" (ink 94–96 px wide) |
| Disabled | the enabled button at α 0.49–0.52 throughout (body, rim, shadow); label black α 0.5 | openfile 366,333 over the pinstripe |

## Default (pulsing) button

| Figure | Value | Read at |
|---|---|---|
| Geometry | the same as the push button (21 + 2, r 10.5) | shutdownwindow-1 353,115 |
| Body profile | `d2d3ec` at the top … `77ace0` at mid-height, then `478fd8` … `95dbff` at the foot (one captured frame of the pulse) | shutdownwindow-1 x396 y115–135 |
| Cap shading | rows 5–14 rel: `#0040b0` at α 0.80, 0.78, 0.67, 0.48, 0.24, 0.17, 0.13, 0.09, 0.05, 0 across columns 2–12; rows 15–16 at half that | shutdownwindow-1 x355–365 |
| Rim | `#00006e` at the top through `#051ba3` at mid-height to black α 0.64; about 1.6 px thick on the upper curves | shutdownwindow-1 x396 and the cap columns |

## Checkbox

| Figure | Value | Read at |
|---|---|---|
| Box | 14×14 at (2,2) in an 18×18 frame; radius about 2.5 | display-1 276,301; power-1 64,222 |
| Off profile (rows 3–14 rel) | `fc f4 ef ec ea da df e6 ed f6 ff ff` | display-1 x285 |
| On profile | `d4e1f4 a4c7e9 92bbe6 8cb9e6 80b2e4 4e96e2 5da5ee 6db4fe 7fc4ff 8dd6ff a5f2ff b9ffff` | power-1 x73 |
| Rim, off | `#6f6f6f` top, `#888888`–`#b6b6b6` sides, `#262626` bottom | display-1 x285, row 310 |
| Rim, on | `#00006a` top through `#368ae3` to `#262626` bottom | power-1 x73, row 231 |
| Shadow | α 0.18 under the box (row 16), 0.025 one row below that; 0.10 at the sides | display-1 x285 y317–318 |
| Check mark | a 2-px black stroke from (5,6) through (8.8,11.2) to (15.4,0.4) rel; it overhangs the top-right of the box | power-1 64,222 |

## Radio button

| Figure | Value | Read at |
|---|---|---|
| Off | circle radius 7.5, centred between pixel columns, in an 18×17 frame | appearance-1 247,217 |
| On | a 14×15 ellipse (one row taller than the off circle) | appearance-1 247,238 |
| Off rim | `#3a3a3a` top, `#a8a8a8` at mid-height, `#444444` bottom | appearance-1 x256 |
| On rim | `#0e0e80` top through `#0050c4` to `#464646` bottom; about 2 px thick on the upper curve | appearance-1 x256 y238–254 |
| Dot | black, radius about 2, centred 7.2 rows down | appearance-1 x256 y245 |
| Shadow | α 0.18 one row down, 0.012 two rows down | appearance-1 x256 y233–234 |

## Pop-up menu (regular)

| Figure | Value | Read at |
|---|---|---|
| Height | 21-px body plus 2 shadow rows; radius 5 | appearance-1 248,95 |
| Body profile | `fc f6 f0 ee ed ed ec ec e1 e6 e9 ec ef f3 f6 f8 fc ff ff` | appearance-1 x358 |
| Cap | 21 px wide at the right end, blue gel; edge column at w-22 | appearance-1 x364–384 |
| Arrows | up triangle with apex (w-12.3, 3.5) and base y 8; down triangle with base y 12 and apex 16; 5 px wide; black | appearance-1 x371–376 |
| Shadow | α 0.15 (sides and the row under), 0.012 the row below | appearance-1 y117–118 |
| Disabled | body, rims and arrows at α 0.5; the cap a grey gel (`f4 ef eb …`) at α 0.6 | display-1 369,182 |

## Pop-up menu (small; a pull-down)

| Figure | Value | Read at |
|---|---|---|
| Height | an 18-px body plus 2 shadow rows; radius about 5 | font-1 x150 y194–213 |
| White profile | `fc f6 f1 ee ed ec ed e1 e5 e9 ed f1 f4 f7 fc ff` | font-1 x150 |
| Cap | 18 px wide; profile `dde1f4 bdd3ef a9c9eb 9ac1ea 94bdea 8ebbeb 83b5ec 64a8f2 6bb0f6 7ec1ff 8ccdff 96d7ff 9edfff a9e6ff b1f3ff bbffff` | font-1 x205 y195–210 |
| Rim | top `#808080` (white part) or `#00005f` (cap); bottom `#4e4e4e` (white) or `#404040` (cap) | font-1 rows 194 and 211 |
| Pull-down arrow | one black triangle 7×4, rows 6–9 rel, centred 10.5 px from the right | font-1 x203–209 y200–203 |

## Text field and focus ring

| Figure | Value | Read at |
|---|---|---|
| Bezel | top line `#7c7c7c`, then `#c3c3c3`; sides `#c3c3c3` with an inner `#f0f0f0`; bottom `#dddddd`; white inside | font-1 259,48 (x263, y48–70) |
| Text | at x 4, baseline h-6 | tasks-1 field 73,35 |
| Focus halo | `#7cadd7`, 3 px outside the bezel, α 0.24 / 0.52 / 0.80 / 0.52 / 0.27 across the rings | tasks-1 x100 y32–59 |
| Caret | black, 1 px, column 4 rel, rows 3 to h-3 | tasks-1 x77 |

## Slider

| Figure | Value | Read at |
|---|---|---|
| Track | 5 px tall at rows 4–8 rel, radius 2.5; profile `53 73 73 73 73`; shadow α 0.16 / 0.11 | power-1 x177 y168–180 |
| Knob | 15 px wide, flat-topped, pointing down; tip at row 20 rel | power-1 x214–228 |
| Knob position | centre x = 8.5 + value × (w − 17) | power-1 (value 0.2 → x 74 rel) |
| Knob profile | `cbd5ec` at the top … `dfffff` at the foot (blue gel) | power-1 x221 |
| Ticks | 1×5 px `#808080`, every 22 px, rows 20–24 rel, starting at x 8 rel | power-1 row 190 |

## Stepper

| Figure | Value | Read at |
|---|---|---|
| Frame | 15×24: a 13-px-wide body of 22 rows, 1-px side shadow, 2 shadow rows | timedate-1 x464–478 y154–177 |
| Shape | rounded rect, radius about 4.5 (flat top and bottom; not a capsule) | timedate-1 rows 154–158 |
| Body profile | `fb f5 ef ed ec eb ec ec eb e0 e5 e9 ec ee f2 f4 f8 fb ff ff` | timedate-1 x471 |
| Rim | `#888888` top, `#b4b4b4`–`#c9c9c9` sides, `#4f4f4f` bottom | timedate-1 x471, row 164 |
| Arrows | black triangles 5 wide × 4 tall: up, rows 3–7 rel; down, rows 14–18; centred | timedate-1 x469–473 |
| Shadow | α 0.12 below and beside the body; 0.06 at the side strip | timedate-1 x471 y176–177 |

## Disclosure triangle

| Figure | Value | Read at |
|---|---|---|
| Glyph | pixel art 7×11: a black outline with a `#ccccff` / `#9999ff` / `#6666cc` fill and a grey shadow (`#808080`, `#bfbfbf`) to the lower right | tasks-1 x34–40 y411–421 |

## Search field (Finder toolbar)

| Figure | Value | Read at |
|---|---|---|
| Size | 120×20 capsule; no magnifier, no outer shadow | filemanager-2 x487–606 y34–53 |
| Rim | `#6d6d6d` top, `#aaaaaa` at mid-height, `#e3e3e3` bottom; about 2 px thick on the upper curves | filemanager-2 x550, x487 |
| Inner shadow | black α 0.25 one row inside the top, fading to 0 by mid-height | filemanager-2 x550 y35–37 |

## Added in the fix round (F2, 2026-11-28)

| Figure | Value | Reference, how read |
|---|---|---|
| Disabled pop-up label | #999999 (darkest ink) | display-1 "85 Hertz", region 376–470 × 185–202 |
| Disabled push-button label | #7f7f7f (darkest ink) | openfile "Open", region 385–422 × 337–350 |
| Disabled button dimming | 0.49–0.52 of the enabled button at every rim point | openfile, columns 278/372 and 300/400 (Cancel vs Open) |
| Push-button side halo | one column outside the frame, rows 5–16, peak ≈3.5 % black at rows 10–11 | aboutgui x106 y283–294; power-1 x443 y316–326; shutdownwindow-1 x352 y120–131 |
| Graduated slider track | rows 4–10: #535353 #737373 #939393 #a8a8a8 #b6b6b6, shadow #c3c3c3 #cacaca | keyboard-1 col x150; power-1 col x300 (second slider) |
| Graduated section start | frame x74.5 (x221 half-covered) | power-1 row y253 |
| Keyboard slider ticks | 7, at frame x 8 30 52 75 97 119 142 (floored) | keyboard-1 row y199 |
| Square bezel (time field) | 80×22; top 2 rows and left 2 cols #555555; #aaaaaa row h-2 and col w-2; white col w-1, row h-1 | timedate-1 x382–461, y155–176 |
| Text selection | #bfd8fa, flat | keyboard-1 x229–390, y248–264 |
| Focus ring, openfile | outer rows α 0.36, 0.59, 0.82; rim 0.89; inner row untinted | openfile col x200, y295–298 and y319–322 |
| Pop-up side rim shading | top to bottom #8b8b8b, #a7a7a7 (¼), #b8b8b8, #bdbdbd (½), #c3c3c3, #cbcbcb, then the bottom curve to #4e4e4e | openfile column 150, y45–62 |
| Pop-up cap rim thickness | ≈1.5–2 px around the curves (corners x151 y44–45, x152 y43–44 dark) | openfile |
| Focus ring bottom halo row | alpha 0.28 (top 0.24) | keyboard-1 row 269, tasks-1 row 59 |
| Push-button third shadow row | 1 level (≈0.5 % black), inset 9 px each end; second row a level darker over the same span | openfile y355–356 x47–172; power-1 y333–334; shutdownwindow-1 y138 |
| Unselected radio middle-row rim | frame x2/x15 #b0/#ac, halo x1/x16 #d1 | appearance-1 row 225 |
