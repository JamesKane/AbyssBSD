# Metrics: window chrome, menus and the shell (group G1)

- Date: 2026-11-28
- Read with `tools/survey/refpx.py` from the Guidebook Gallery 10.2 images
  (1×, Aqua Blue). Image coordinates; "rel" means relative to the part's
  rect. Each figure gives the reference and the line it was read along.
- These are measurements, written into draw lists as data (row profiles,
  sizes, colours), not traced artwork.

## Standard window

| Figure | Value | Read at |
|---|---|---|
| Window body | x14–608 (595 px) in `menu-1`; the shadow is outside | `menu-1` rows 11, 200 |
| Title bar | 23 rows: row 0 the top edge, rows 1–21 the profile, row 22 a `#7f7f7f` line | `menu-1` x=200 and x=400, `aboutgui` x=150, `filemanager-2` x=300 (identical) |
| Title bar profile, rows 1–21 | `ff ff f1 ea f1 fe f0 e9 ef fd ee e6 ec f8 e8 e0 e4 ef e1 d9 de` (grey) | `menu-1` x=200 |
| Top edge | `#c0c0c0` over white: 25 % black (it darkens what is behind an inactive window) | `menu-1` row 0, `full` row 76 |
| Top corners | an antialiased ring of about 4.5 px radius: x16 y1, x15 y2, x14 y3, the edge from x19 on row 0 | `menu-1` rows 0–6 |
| Side sheen | 3 px each side, white α 0.95/0.67/0.30 at the top down to 0.40/0.25/0.11 at the foot | `menu-1` rows 1–21, x14–16 and x606–608 (symmetric) |
| Inactive title bar | the same profile at 75 % opacity (`#cddae9` over `#3769a4` on row 1); the line under it stays opaque `#7f7f7f` | `full` x=400 and x=600, y76–98 |
| Body pinstripe | `#ffffff #eeeeee #e6e6e6 #eeeeee`, white on window rows ≡ 1 (mod 4) | `menu-1` x15 y80–470, `aboutgui` x20 y23–336 (the window's last row is `#eeeeee`) |
| Title text | Lucida Grande 13 regular, black, centred; ink rows 6–17 (cap top 6) | `menu-1` "System Preferences", x237–355 |
| Group separator (rule) | 1 px `#b3b3b3`, 15 px in from each side | `menu-1` y175, x29–593 |
| Window shadow | sides: 14 px, `9f ac b7 c1 cb d3 db e3 e9 ef f3 f7 fb fd` outward from the window; foot: 23 px, `51 58 5f 69 72 7c 88 93 a0 ab b6 c1 cb d3 db e2 e9 ee f3 f7 fa fd fe`; none above (the shots crop at the window's top). Identical within a level in three references | `menu-1` row 248, column 311; `texteditor` row 248, column 251; `aboutgui` row 180, column 157 |
| Window shadow, model | a blurred rectangle: the window spread 0.5 px at the sides and foot, moved 7.875 px down, its top edge 2 px above that; Gaussian σ 6.475 px; 76 % black. Every pixel of both profiles, the bottom-left corner (rows 337, 340, 345) and the top of the sides (rows 5, 10) within 5 levels; it is separable (corner = side × foot ÷ opacity) | fitted to `aboutgui` and the profiles above (PHASE2 P2.12) |
| Window shadow, inactive | no reference on a plain background: §5 route, `window-shadow-inactive.md` | — |

## Traffic lights (standard window)

| Figure | Value | Read at |
|---|---|---|
| Drop | **13 px across, 14 px tall**: rim x23–35 and y4–17 (the bottom rim row y17 is `#424242`); an ellipse centred (29.5, 11). Identical, pixel for pixel, down column x29 and along row y11 in `menu-1`, `aboutgui`, `appearance-1`, `power-1`, `display-1`, `filemanager-2`, `keyboard-1` and `timedate-1` (F1, 2026-11-28). The earlier "13 vs 14" disagreement compared the width in one reference with the height in another | all window references, column x29, row y11 |
| Box | 15 × 15 from window x 8, y 3 | `menu-1`, `filemanager-2` |
| Spacing | centres 22 px apart (x29, x51, x73 in image space) | `menu-1` row 11 |
| Rim | near black at the top (`#090909`), dark and tinted at the sides (close `#6b0707`) | `filemanager-2` column 29 |
| Body, centre column | close: `c4554a d0574b e47264 f8877c fe9b8e ffa89c ffb8ab fdbcaf` (rows 8–15); minimise: `e1a034 … fdfd95`; zoom: `6fae3a … d8fd9b` | `filemanager-2` x29, x51, x73 |
| Gloss | rows 5–7, near white (`f3e6e6` on close) | same |
| Shadow | rows 18–21 under the drop: `777777 aeaeae cdcdcd dddddd` (black 0.55, offset 1.5, blur 2 reproduces it within 1–7 levels) | same |
| Disabled (grey) | a `#929292` rim; body `e5 f9 e6 d6 de ec ea ec f3 fa f0 e4` down the centre (a dip under the gloss, a caustic near the bottom), bottom rim `#a4a4a3` | `menu-1` x=73 y4–17 |
| Toolbar pill | 20 × 10 (x580–599, y6–15); rim `#555555` on top, `#8d8d8d` at the sides, `#3c3c3c` below; body rows `f7 f4 d9 cb df f9 ff ff`; 1 px shadow under | `menu-1` |

## Separators

| Figure | Value | Read at |
|---|---|---|
| Pane separator (horizontal) | 1 px, **black at 42 %** over whatever lies beneath: `94` over white, `8a` over `ee`, `85` over `e6` (a constant 0.58 factor) | `display-1` y221, `appearance-1` y200 and y319 |
| Pane separator (vertical) | the same, 1 px wide: `94 8b 87 8b` over the pane stripe `ff f1 ea f1` | `keyboard-1` x311, y146–227 |
| Show All grid rule | lighter, about 22 % (`#b3b3b3` over `e6`) | `menu-1` y175 |

## Resize grip

| Figure | Value | Read at |
|---|---|---|
| Grip | three 45° antialiased lines of 10, 6 and 2 dots, on the diagonals dx + dy = 11, 7, 3 from the window body's last pixel (dx, dy ≥ 1) | `font-1` x293–305 y210–221; `openfile` (body corner x463, y372) |
| Dot | black at 47 % (`#7f` on `ee`, `#87` on `ff`, `#7b` on `e6`); 14 % on its left, 6 % on its right | same |

## Utility window (panel)

| Figure | Value | Read at |
|---|---|---|
| Title bar | 16 px of the body pinstripe (white on rows 2, 6, 10, 14), a `#c0c0c0` top edge, a `#737373` line at row 16 | `font-1` x=100 |
| Frame | square corners; a `#c0c0c0` 1 px line outside the body at the sides (x5, x306); a lighter, 5 px shadow | `font-1` rows 8 and 30 |
| Lights | 11 × 11 rings at x13–23, 31–41, 49–59 (centres 18 px apart), y3–13; inactive: dark rim (`#575757` top, `#858585` sides, `#636363` bottom), interior `f9 da bd d0 e8 fc ff ff` over a `#999999` row, a horizontal lens falloff (`9c ce d9 e4 e8` toward the centre); disabled (minimise): rim `#b1b1b1`–`#bebebe`, interior `ed e5 e4 e1 e6 f2 ff f4` over `#c7c7c7` | `font-1` row 8, columns 18, 36, 54 |
| Panel body | the pane pinstripe `ff f1 ea f1` | `openfile` (dialog body) |

## Toolbar (System Preferences)

| Figure | Value | Read at |
|---|---|---|
| Band | y23–77 (55 rows) of the band pinstripe `#ffffff #fafafa #e9e9e9 #fafafa`, white on rel rows ≡ 1 | `menu-1`, 368 pure columns (e.g. x142–150) |
| Foot line | `#a3a3a3` at y78 | `menu-1` |
| Divider after Show All | 1 px `#808080` dots every 3 px, rows 26–74 (rel 3–51), x85 | `menu-1` column 85 |
| Tab-pane pinstripe | `#ffffff #f1f1f1 #eaeaea #f1f1f1` | `power-1` x400 y160–195 |

## Menu bar and menus

| Figure | Value | Read at |
|---|---|---|
| Menu bar | 22 px: rows 0–19 the band pinstripe with white on rows 2, 6, 10, 14, 18 (row 0 `#e9e9e9`, row 1 white too), row 20 `#d4d4d4`, row 21 `#757575` | `empty` x=500, `full` x=900 |
| Screen corners | black, about 4 px radius by eye (refitted below: 6) | `empty` x0–4, x1019–1023 |
| Selected title | the blue pinstripe `#285cb7 #346cbe #3973c1 #336abd` (light on rows 2, 6, …), row 20 `#2557b4`, row 21 `#113383` | `full` "Address Book" x45–162 |
| Screen corners (menu bar) | black outside a 6 px quarter circle at each top corner (4 px was recorded before; `empty` and `full` agree on 6) | `empty`, `full` x0–5, x1018–1023, y0–4 |
| Menu bar titles | the system menu's box x11–45 around its mark (ink about x20–35); titles touch from x45, each its text with 9 px before it and 11 after ("Finder" box 45–110, "Address Book" 45–163); 14 pt, baseline 16 px from the top. Judged in PHASE4 S2.9: each title's ink starts within 2 px of `empty` with the substitute font | `empty`, `full` rows 0–21 |
| Menu | x45–249 (205 wide for this menu), y22–198; square corners; no frame line | `full` |
| Menu paper | the band pinstripe at about 95 % opacity, white on rel rows ≡ 0; tinted by what is under it (`#f4f6f9` over the blue desktop) | `full` x=240 y22–198 |
| Items | 19 px; 4 px above the first and below the last; text cap top at item+3, baseline at item+13 | `full` ink rows of each item |
| Separator | 12 px of plain paper (no line) | `full` (Preferences… → Services; Show All → Quit) |
| Highlighted item | full width; `#346cbe` with `#3973c1` on rel rows 2, 6, 10, 14 and `#2c61b9` on rows 4, 8, 12, 16 | `full` y45–63 |
| Submenu arrow | `#59595a` triangle, item rows 3–12, x from w−19 to a tip at w−10.5 | `full` x231–238, y80–89 |
| Item text | 14 pt (cap height 10 px: cap top item+3, baseline item+13); ink from 22 px inside the menu's left edge | `full` x67 (menu x45), rows 30–38 and 64–70 |
| Key equivalents | right-aligned, ink ending 12–14 px inside the menu's right edge; the column starts 12 px after the longest title, keyed or not (`full`: the menu is 205 px, as its contents make it) | `full` "Hide" and "Quit" rows, x235–237 (menu right edge x249) |
| Menu shadow | to the right and below: `#999999` just under the menu, ramping out | `full` column 240 y199– |

## Menu extras

| Figure | Value | Read at |
|---|---|---|
| Volume | a 22 × 18 box at x888, y2; a `#303030` speaker (a 7 × 4 body at rel x2–8, y7–10, the cone to rel x9, y3–14); three `#1e1e1e`–`#272727` waves, centred (8, 9) with radii about 4.5, 7.5 and 10.5 | `empty` x887–909, y2–19 |

## Dock (10.2)

| Figure | Value | Read at |
|---|---|---|
| Shelf | x75–948, top at y693, running off the bottom; square corners | `empty` |
| Body | white at 40 % over the desktop (`#7488b2` over `#183b7f`, `#85a4c9` over `#3366a5`) | `empty` column 78, row 740 |
| Edge | 15 % black outline top, left and right (`#15316c` over `#183b7f`); the first row and the side columns are 50 % white (`#8c9cc0`) | `empty` rows 693, 694; columns 75–76, 947–948 |
| Separator | `#275288` 1 px between two `#98b1cf` columns | `empty` x799–801 |
| Running mark | a black triangle, 9 wide and 5 tall, under the icon | `empty` x108–116, y762–766 |
